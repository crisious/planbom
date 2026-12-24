//! Walkthroughs with Navisworks models (`--screenshot X.png --demo=NAME`), all with the example
//! model: opening it from the library, importing it as a file, picking, hiding, counting for
//! the BOM and building elements. A name ending in "-en" runs in English. Names starting with
//! "nwd-look" only open a model for a picture of one step: the one named by PLANBOM_NWD, or
//! the example.

use crate::app::{App, Pane, Tab};
use crate::demo::{Step, Target};
use crate::examples::Totals;
use crate::i18n::is_english;
use crate::model::*;
use crate::nwlink::Kind as Nw;
use crate::nwqty::{self, Unit};
use crate::nwview::Pick;
use crate::ribbon::{Action, Cmd};
use crate::schedule::{self, Sched};
use eframe::egui;

pub fn script(name: &str) -> Option<Vec<Step>> {
    let mut v = if let Some(what) = name.strip_prefix("nwd-look") {
        look_script(what.trim_start_matches('-').trim_end_matches("-en"))
    } else if name.starts_with("nwd-import") {
        import_script()
    } else if name.starts_with("nwd-far") {
        far_script()
    } else if name.starts_with("nwd-many") {
        many_script()
    } else if name.starts_with("nwd-pick") {
        pick_script()
    } else if name.starts_with("nwd-bom") {
        bom_script()
    } else if name.starts_with("nwd-build") {
        build_script()
    } else if name.starts_with("nwd-tree") {
        tree_script()
    } else if name.starts_with("nwd-link") {
        link_script()
    } else if name.starts_with("nwd-bad") {
        bad_script()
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

/// The example as a file on the disk.
fn example_file() -> std::path::PathBuf {
    let p = std::env::temp_dir().join("planbom_demo_coordination.nwd");
    let _ = std::fs::write(&p, crate::nwsample::coordination(is_english()));
    p
}

fn import(a: &mut App) {
    let p = std::env::var_os("PLANBOM_NWD").map_or_else(example_file, |p| p.into());
    a.import_nwd_path(&p);
}

/// Where the example lies when it is exported in survey coordinates, as real projects often
/// are: some 200 km east and 550 km north of the origin, 31.5 m above it. Its levels stay at
/// 0, 4 and 8 m: Revit gives them from the project's own base point.
const FAR: [f64; 3] = [203_456_000.0, 551_234_000.0, 31_500.0];

fn far_file() -> std::path::PathBuf {
    let p = std::env::temp_dir().join("planbom_demo_far.nwd");
    let _ = std::fs::write(&p, crate::nwsample::coordination_at(is_english(), FAR, true));
    p
}

/// How much of a view the model fills (0..1, the larger of width and height), and whether
/// all of it is inside.
fn fill(r: egui::Rect, pts: &[egui::Pos2]) -> (f32, bool) {
    let b = egui::Rect::from_points(pts);
    ((b.width() / r.width()).max(b.height() / r.height()), r.expand(1.0).contains_rect(b))
}

/// Elements of the model that the plan of the current level cuts or shows from above.
fn in_plan(a: &App) -> usize {
    let Some(s) = a.nw.scene(0) else { return 0 };
    let z = a.proj.levels[a.level()].elev;
    (0..s.boxes.len()).filter(|i| s.shows(*i) && s.boxes[*i].0[2] < z + 3000.0 && s.boxes[*i].1[2] > z - 350.0).count()
}

fn plan_fill(a: &App) -> (f32, bool) {
    let Some((lo, hi)) = a.nw_bounds_plan() else { return (0.0, false) };
    fill(a.plan_rect, &[a.plan_cam.w2s(a.plan_rect, lo), a.plan_cam.w2s(a.plan_rect, hi)])
}

fn fill_3d(a: &App) -> (f32, bool) {
    let (Some((lo, hi)), Some(r)) = (a.nw_bounds_3d(), a.marks.get("view3d").copied()) else { return (0.0, false) };
    let pts: Vec<egui::Pos2> = (0..8).map(|i| a.cam3d.project(r, crate::view3d::v3(if i & 1 == 0 { lo.x } else { hi.x }, if i & 2 == 0 { lo.y } else { hi.y }, if i & 4 == 0 { lo.z } else { hi.z }))).collect();
    fill(r, &pts)
}

/// A model in survey coordinates: it must come into view, on levels that fit it.
fn far_script() -> Vec<Step> {
    use Step::*;
    let mut v = vec![
        Wait(20),
        Do(|a| a.import_nwd_path(&far_file())),
        Until("the file is read", |a, _| a.nwin.dialog.is_some()),
        Wait(8),
        Check("it starts a project of its own, moved to the origin", |a, _| a.nwin.dialog.as_ref().is_some_and(|d| d.fresh && d.place == crate::nwimport::Place::Centre)),
        Click(Target::Mark("nwd_ok")),
        Until("the model is linked", |a, _| a.nw.scene(0).is_some()),
        Wait(16),
        Check("the levels are those of Revit, and the model stands on them", |a, s| {
            let l: Vec<f32> = a.proj.levels.iter().map(|l| l.elev).collect();
            let Some(sc) = a.nw.scene(0) else { return false };
            let walls = (0..sc.boxes.len()).filter(|i| sc.file.info.items[*i].kind == Nw::Wall).map(|i| sc.boxes[i].0[2]).fold(f32::MAX, f32::min);
            s.clear();
            s.extend(l.iter().map(|z| *z as f64));
            s.push(walls as f64);
            l == [0.0, 4000.0, 8000.0] && walls.abs() < 300.0
        }),
        Check("the plan shows the storey", |a, s| {
            s.clear();
            s.push(in_plan(a) as f64);
            in_plan(a) > 60
        }),
        Check("the plan shows all of the model, large", |a, s| {
            let (f, all) = plan_fill(a);
            s.clear();
            s.push(f as f64);
            all && f > 0.6
        }),
        Check("the 3D view shows all of the model, large", |a, s| {
            let (f, all) = fill_3d(a);
            s.clear();
            s.push(f as f64);
            all && f > 0.6
        }),
    ];
    settle(&mut v);
    v
}

/// Whether the last frame drew all there was, in what the graphics card takes.
fn drew_all(a: &App, s: &mut Vec<f64>) -> bool {
    s.clear();
    s.push(a.drew_points as f64);
    !a.drew_less && a.drew_points < crate::drawcheck::BUDGET
}

/// What building elements from a very large plant model leaves in a project: 200,000 small
/// pieces of equipment and 20,000 pipes on one level. Drawn one by one, they once sent more to
/// the graphics card than it takes, and the program stopped.
fn many_script() -> Vec<Step> {
    use Step::*;
    let mut v = vec![
        Wait(20),
        Do(|a| {
            a.replace_project(Project::blank(), None);
            let lvl = a.level();
            for i in 0..200_000u32 {
                let p = p2((i % 500) as f32 * 120.0, (i / 500) as f32 * 120.0);
                a.proj.add(lvl, Kind::Equip { p, w: 80.0, d: 80.0, h: 80.0, rot: 0.0, et: EquipType::Pump, name: format!("P-{i}") });
            }
            for i in 0..20_000u32 {
                let s = p2((i % 100) as f32 * 600.0 + 60.0, (i / 100) as f32 * 240.0 + 60.0);
                a.proj.add(lvl, Kind::Pipe { a: s, b: s + p2(480.0, 0.0), dia: 25.0, z: 2800.0, sys: PipeSys::ColdWater });
            }
            a.changed();
            a.plan_cam_init = false;
            a.cam3d_init = false;
            clock(None);
        }),
        Wait(30),
        Do(|_| clock(Some("with all of them in view"))),
        Check("all of them in view: the frame is small enough for the graphics card", |a, s| a.proj.elements.len() == 220_000 && drew_all(a, s)),
        Check("the 3D view draws them as one picture", |a, s| {
            let n = a.faces3d.as_ref().map_or(0, |f| f.1.len());
            s.clear();
            s.push(n as f64);
            n > crate::view3d::MANY_FACES
        }),
        // the plan close up, 6 m across: each piece is drawn in full and can be picked
        Do(|a| {
            a.maximized = Some(Pane::Plan);
            a.plan_cam = crate::plan::PlanCam { center: p2(30_000.0, 24_000.0), scale: 1300.0 / 6_000.0 };
            a.plan_cam_init = true;
        }),
        Wait(20),
        Check("close up in the plan, all is drawn", drew_all),
        Click(Target::W(30_000.0, 24_000.0)),
        Wait(6),
        Check("a click picks the piece under the pointer", |a, _| {
            a.sel.len() == 1 && a.sel.iter().all(|i| matches!(a.proj.get(*i).map(|e| &e.kind), Some(Kind::Equip { p, .. }) if p.dist(p2(30_000.0, 24_000.0)) < 50.0))
        }),
        // smaller than the properties offer (from 100 mm): shown, and left as it is
        Wait(10),
        Check("picking it leaves it as it was", |a, _| {
            !a.dirty && a.sel.iter().all(|i| matches!(a.proj.get(*i).map(|e| &e.kind), Some(Kind::Equip { w, d, h, .. }) if *w == 80.0 && *d == 80.0 && *h == 80.0))
        }),
        // the plan 20 m across, where they are small boxes
        Do(|a| a.plan_cam.scale = 1300.0 / 20_000.0),
        Wait(10),
        Check("20 m across in the plan, all is drawn", drew_all),
        // the 3D view close up, 60 m across, as when the crash came
        Do(|a| {
            a.maximized = Some(Pane::ThreeD);
            a.cam3d.target = crate::view3d::v3(30_000.0, 24_000.0, 1000.0);
            a.cam3d.scale = 1300.0 / 60_000.0;
            a.cam3d_init = true;
            clock(None);
        }),
        Wait(30),
        Do(|_| clock(Some("in the 3D view, close up"))),
        Check("close up in the 3D view, all is drawn", drew_all),
        // back to both views, all in view
        Do(|a| {
            a.maximized = None;
            a.plan_cam_init = false;
            a.cam3d_init = false;
        }),
        Wait(20),
        Check("both views again, all is drawn", drew_all),
    ];
    settle(&mut v);
    v
}

fn look_script(what: &str) -> Vec<Step> {
    use Step::*;
    let mut v = vec![Wait(20), Do(import), Until("the model is read", |a, _| a.nwin.dialog.is_some()), Wait(6)];
    if what == "dialog" {
        settle(&mut v);
        return v;
    }
    v.extend([Click(Target::Mark("nwd_ok")), Until("the model is linked", |a, _| a.nw.scene(0).is_some()), Wait(12)]);
    match what {
        "tree" => v.push(Do(|a| a.open_nwd(0))),
        "qty" => v.push(Do(|a| a.open_nwd(1))),
        "bom" => v.extend([
            // everything counted, into the BOM
            Do(|a| a.open_nwd(1)),
            Wait(10),
            Click(Target::Mark("nwd_tick_all")),
            Wait(10),
            Do(|a| {
                let t0 = crate::platform::millis();
                let rows = schedule::build(Sched::Bom, &a.proj, &a.joins, None).rows;
                let t1 = crate::platform::millis();
                for _ in 0..10 {
                    let _ = schedule::build(Sched::Bom, &a.proj, &a.joins, None);
                }
                let again = (crate::platform::millis() - t1) / 10.0;
                let kg = a.proj.cad_qty.iter().filter(|q| q.unit == "kg").count();
                eprintln!("  {} quantities in the BOM ({kg} in kg), {} BOM rows, listed in {:.1} ms (then {again:.1} ms)", a.proj.cad_qty.len(), rows.len(), t1 - t0);
                a.nwui.open = false;
            }),
            // how long a frame takes with the long BOM open, against one without it
            Wait(10),
            Do(|_| clock(None)),
            Wait(30),
            Do(|a| {
                clock(Some("without the BOM"));
                a.schedule = Some(Sched::Bom);
            }),
            Wait(10),
            Do(|_| clock(None)),
            Wait(30),
            Do(|_| clock(Some("with the BOM open"))),
        ]),
        "build" => v.push(Do(|a| a.open_nwd(2))),
        "link" => v.push(Do(|a| a.open_nwd(3))),
        "insert" => v.push(Do(|a| {
            a.tab = Tab::Insert;
            for k in ["links", "nwlinks"] {
                a.browser_open.insert(k.into(), true);
            }
        })),
        "pick" => v.push(Do(|a| {
            // something of the size of a duct in the middle of the model
            let Some(s) = a.nw.scene(0).cloned() else { return };
            let items = &s.file.info.items;
            let want = [Nw::Duct, Nw::Pipe, Nw::Equip, Nw::Wall, Nw::Beam, Nw::Other];
            let Some(i) = want.iter().find_map(|k| items.iter().enumerate().filter(|(i, it)| it.kind == *k && s.shows(*i)).max_by(|a, b| a.1.len.total_cmp(&b.1.len)).map(|x| x.0)) else { return };
            a.nw_click(Some((0, i as u32)), Default::default());
            a.nw_zoom_to((0, i as u32));
        })),
        "built-near" | "built-near-hide" | "built-near3d-hide" => {
            v.extend([
                Do(|a| a.open_nwd(2)),
                Wait(6),
                Click(Target::Mark("nwd_build")),
                Wait(20),
                Do(|a| {
                    eprintln!("  {}", a.nwui.msg);
                    a.nwui.open = false;
                }),
                Wait(10),
            ]);
            if what.ends_with("-hide") {
                v.push(Do(|a| {
                    for l in &mut a.proj.nwlinks {
                        l.visible = false;
                    }
                }));
            }
            // close up where most of the built elements stand: 60 m across
            let near3d = what.starts_with("built-near3d");
            v.extend([
                Do(if near3d {
                    |a: &mut App| {
                        let (x, y) = middle(a);
                        a.maximized = Some(Pane::ThreeD);
                        a.cam3d.target = crate::view3d::v3(x, y, 3000.0);
                        a.cam3d.scale = 1300.0 / 60_000.0;
                        a.cam3d_init = true;
                    }
                } else {
                    |a: &mut App| {
                        let (x, y) = middle(a);
                        a.plan_cam = crate::plan::PlanCam { center: p2(x, y), scale: 650.0 / 60_000.0 };
                        a.plan_cam_init = true;
                    }
                }),
                Wait(20),
                // how long a frame takes now
                Do(|_| clock(None)),
                Wait(30),
                Do(|_| clock(Some("close up"))),
                Do(|a| a.plan_cam.scale *= 1.02),
                Do(|_| clock(None)),
                Wait(30),
                Do(|_| clock(Some("close up, after a zoom"))),
            ]);
        }
        // the interference and airflow checks on all that was built, with the model linked
        "built-clash" => v.extend([
            Do(|a| a.open_nwd(2)),
            Wait(6),
            Click(Target::Mark("nwd_build")),
            Wait(20),
            Do(|a| {
                eprintln!("  {}", a.nwui.msg);
                a.nwui.open = false;
            }),
            Wait(6),
            Do(|a| {
                a.open_clash();
                let by: std::collections::BTreeMap<String, usize> = a.clash.found.iter().fold(Default::default(), |mut m, c| {
                    *m.entry(format!("{:?}-{:?}", c.groups.0, c.groups.1)).or_default() += 1;
                    m
                });
                eprintln!("  {} elements, {} linked items: {} clashes in {:.0} ms {by:?}", a.proj.elements.len(), a.link_solids().len(), a.clash.total, a.clash.took);
                // with the linked model: of what kind, made from that model or not, and how deep
                let mut kinds: std::collections::BTreeMap<String, [usize; 4]> = Default::default();
                for c in &a.clash.found {
                    let (crate::clash::Who::Own(id), crate::clash::Who::Link((k, i))) = (c.a, c.b) else { continue };
                    let Some(s) = a.nw.scene(k) else { continue };
                    let made = a.proj.get(id).is_some_and(|e| e.note.starts_with("NWD "));
                    let it = &s.file.info.items[i as usize];
                    let (lo, hi) = s.boxes[i as usize];
                    let diag = (hi[0] - lo[0]).min(hi[1] - lo[1]).min(hi[2] - lo[2]) > 300.0;
                    let row = kinds.entry(format!("{:?}", it.kind)).or_default();
                    row[0] += 1;
                    row[1] += made as usize;
                    row[2] += (c.depth < 50.0) as usize;
                    row[3] += diag as usize;
                }
                eprintln!("  with the link (kind: [all, made from it, under 50 mm, box over 300 mm every way]): {kinds:?}");
                let t1 = crate::platform::millis();
                let r = a.airflow();
                eprintln!("  airflow: {} ducts, {} systems, {} loose terminals in {:.0} ms", r.ducts.len(), r.systems.len(), r.loose.len(), crate::platform::millis() - t1);
                a.air.open = true;
            }),
            Wait(10),
            Do(|_| clock(None)),
            Wait(30),
            Do(|_| clock(Some("with both checks open"))),
            Check("the checks are done and the frames go on", |a, _| a.clash.stamp.is_some() && a.air.cache.is_some()),
        ]),
        "built" | "built-plan" | "built-hide" => {
            v.extend([
                Do(|a| a.open_nwd(2)),
                Wait(6),
                Click(Target::Mark("nwd_build")),
                Wait(20),
                Do(|a| {
                    eprintln!("  {}", a.nwui.msg);
                    a.nwui.open = false;
                }),
            ]);
            match what {
                // the level with the most built elements, all of it in view
                "built-plan" => v.extend([
                    Do(|a| {
                        let mut n = vec![0usize; a.proj.levels.len()];
                        for e in &a.proj.elements {
                            if let Some(k) = n.get_mut(e.level) {
                                *k += 1;
                            }
                        }
                        let most = (0..n.len()).max_by_key(|k| n[*k]).unwrap_or(0);
                        eprintln!("  {} elements, {} on level {most}", a.proj.elements.len(), n.get(most).copied().unwrap_or(0));
                        if let Some(v) = a.proj.views.iter().position(|v| v.level == most && !v.ceiling) {
                            a.cur_view = v;
                        }
                        a.plan_cam_init = false;
                    }),
                    Wait(20),
                ]),
                // the model hidden: the 3D view draws the elements on its own
                "built-hide" => v.extend([
                    Do(|a| {
                        for l in &mut a.proj.nwlinks {
                            l.visible = false;
                        }
                        a.cam3d_init = false;
                        a.plan_cam_init = false;
                    }),
                    Wait(20),
                ]),
                _ => {}
            }
            // how long a frame takes with all of them
            v.extend([Do(|_| clock(None)), Wait(30), Do(|_| clock(Some("after building")))]);
        }
        // a second model (PLANBOM_NWD2) linked into the project, after building elements of the first
        "second" | "built-second" => {
            if what == "built-second" {
                v.extend([
                    Do(|a| a.open_nwd(2)),
                    Wait(6),
                    Click(Target::Mark("nwd_build")),
                    Wait(20),
                    Do(|a| {
                        eprintln!("  {}", a.nwui.msg);
                        eprintln!("  {} elements of the project's own", a.proj.elements.len());
                        a.nwui.open = false;
                    }),
                    Wait(20),
                ]);
            }
            v.extend([
                Do(|a| {
                    if let Some(p) = std::env::var_os("PLANBOM_NWD2") {
                        a.import_nwd_path(std::path::Path::new(&p));
                    }
                }),
                Until("the second model is read", |a, _| a.nwin.dialog.is_some()),
                Wait(6),
                Click(Target::Mark("nwd_ok")),
                Until("the second model is linked", |a, _| a.nw.scene(1).is_some()),
                Wait(30),
            ]);
        }
        "level" => v.push(Do(|a| {
            a.all_levels_3d = false;
            a.cam3d_init = false;
        })),
        "max" => v.push(Do(|a| a.maximized = Some(Pane::ThreeD))),
        "plan" => v.push(Do(|a| a.maximized = Some(Pane::Plan))),
        "near" => v.push(Do(|a| {
            // the plan close up, about 120 m across, where most of the model is
            let Some(s) = a.nw.scene(0).cloned() else { return };
            let mid = |k: usize| {
                let mut c: Vec<f32> = s.boxes.iter().filter(|b| b.0[0] <= b.1[0]).map(|b| (b.0[k] + b.1[k]) * 0.5).collect();
                let n = c.len() / 2;
                (!c.is_empty()).then(|| *c.select_nth_unstable_by(n, f32::total_cmp).1)
            };
            let (Some(x), Some(y)) = (mid(0), mid(1)) else { return };
            a.maximized = Some(Pane::Plan);
            a.plan_cam = crate::plan::PlanCam { center: p2(x, y), scale: 1300.0 / 120_000.0 };
            a.plan_cam_init = true;
        })),
        "near3d" => v.push(Do(|a| {
            // the 3D view close up, about 150 m across, where most of the model is
            let Some(s) = a.nw.scene(0).cloned() else { return };
            let mid = |k: usize| {
                let mut c: Vec<f32> = s.boxes.iter().enumerate().filter(|(i, b)| b.0[0] <= b.1[0] && s.shows(*i)).map(|(_, b)| (b.0[k] + b.1[k]) * 0.5).collect();
                let n = c.len() / 2;
                (!c.is_empty()).then(|| *c.select_nth_unstable_by(n, f32::total_cmp).1)
            };
            let (Some(x), Some(y), Some(z)) = (mid(0), mid(1), mid(2)) else { return };
            a.maximized = Some(Pane::ThreeD);
            a.cam3d.target = crate::view3d::v3(x, y, z);
            a.cam3d.scale = 1300.0 / 150_000.0;
            a.cam3d_init = true;
        })),
        _ => {}
    }
    v.push(Wait(20));
    settle(&mut v);
    v
}

/// Where most of the project's own elements stand: the middle of their points, one by one.
fn middle(a: &App) -> (f32, f32) {
    let mut x: Vec<f32> = vec![];
    let mut y: Vec<f32> = vec![];
    for e in &a.proj.elements {
        if let Some(p) = a.proj.elem_points(e).first() {
            x.push(p.x);
            y.push(p.y);
        }
    }
    if x.is_empty() {
        return (0.0, 0.0);
    }
    let n = x.len() / 2;
    (*x.select_nth_unstable_by(n, f32::total_cmp).1, *y.select_nth_unstable_by(n, f32::total_cmp).1)
}

/// Starts the frame clock (None), or says how long the 30 frames since took each.
fn clock(say: Option<&str>) {
    thread_local!(static AT: std::cell::Cell<f64> = const { std::cell::Cell::new(0.0) });
    let now = crate::platform::millis();
    match say {
        None => AT.with(|t| t.set(now)),
        Some(s) => eprintln!("  frames {s}: {:.1} ms each", (now - AT.with(|t| t.get())) / 31.0),
    }
}

// ---------------------------------------------------------------------------
// what the walkthroughs ask
// ---------------------------------------------------------------------------

/// How many elements of a kind the picked ones are, or -1 when others are among them.
fn picked(a: &App, k: Nw) -> i64 {
    let n = a.nwv.sel.iter().filter(|p| a.nw_item(**p).is_some_and(|(s, i)| s.file.info.items[i].kind == k)).count();
    if n == a.nwv.sel.len() { n as i64 } else { -1 }
}

/// Elements of a kind that are shown.
fn shown(a: &App, k: Nw) -> usize {
    a.nw.scene(0).map_or(0, |s| s.file.info.items.iter().enumerate().filter(|(i, it)| it.kind == k && s.shows(*i)).count())
}

/// Everything but helper lines and rooms.
fn all_shown(a: &App) -> usize {
    a.nw.scene(0).map_or(0, |s| s.file.info.items.iter().enumerate().filter(|(i, it)| !matches!(it.kind, Nw::Helper | Nw::Room) && s.shows(*i)).count())
}

/// Kind of the element at the pointer in the plan.
fn hover_kind(a: &App) -> Option<Nw> {
    a.nwv.hover[1].and_then(|p: Pick| a.nw_item(p)).map(|(s, i)| s.file.info.items[i].kind)
}

/// Quantity of the BOM rows that come from the model, by the size they are listed with.
fn in_bom(a: &App, size: &str) -> f64 {
    let rows = schedule::build(Sched::Bom, &a.proj, &a.joins, None).rows;
    rows.iter().filter(|r| r.price.as_ref().is_some_and(|p| p.0.starts_with(nwqty::PRICE)) && r.cells.iter().any(|c| c == size)).filter_map(|r| r.price.as_ref()).map(|p| p.1 as f64).sum()
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() <= b.abs() * 0.005 + 1e-6
}

/// Open the example from the library, as a person does.
fn from_library() -> Vec<Step> {
    use Step::*;
    vec![
        Wait(20),
        Do(|a| a.run(Action::Cmd(Cmd::Examples))),
        Wait(10),
        Click(Target::Mark("example_6")),
        Until("the example model opens from the library", |a, _| a.nw.scene(0).is_some() && !a.examples.open),
        Wait(16),
    ]
}

/// A file is read, the dialog shows what is in it, and it becomes a project of its own.
fn import_script() -> Vec<Step> {
    use Step::*;
    let mut v = vec![
        Wait(20),
        Do(|a| a.import_nwd_path(&example_file())),
        Until("the file is read", |a, _| a.nwin.dialog.is_some()),
        Wait(8),
        Check("the dialog tells what is in the file", |a, s| {
            s.clear();
            s.push(a.proj.elements.len() as f64);
            let Some(Ok(f)) = a.nwin.dialog.as_ref().map(|d| d.result.as_ref()) else { return false };
            f.info.items.len() == 235 && f.unit_mm() == 304.8 && crate::nwimport::files_in(f).len() == 3 && crate::nwimport::warnings(f).is_empty()
        }),
        Check("a project with things in it is not replaced without asking", |a, _| a.nwin.dialog.as_ref().is_some_and(|d| d.fresh == !(a.dirty || a.file.is_some()))),
        Click(Target::Mark("nwd_here")),
        Wait(4),
        Check("it can go into the open project", |a, _| a.nwin.dialog.as_ref().is_some_and(|d| !d.fresh)),
        Click(Target::Mark("nwd_cancel")),
        Wait(6),
        Check("cancelling changes nothing", |a, s| a.nwin.dialog.is_none() && a.proj.nwlinks.is_empty() && a.proj.elements.len() as f64 == s[0]),
        // now for good, next to what is there
        Do(|a| a.import_nwd_path(&example_file())),
        Until("the file is read again", |a, _| a.nwin.dialog.is_some()),
        Wait(8),
        Click(Target::Mark("nwd_here")),
        Wait(4),
        Click(Target::Mark("nwd_ok")),
        Until("the model is linked into the open project", |a, _| a.nw.scene(0).is_some()),
        Wait(12),
        Check("the project keeps its own elements and levels", |a, s| a.proj.elements.len() as f64 == s[0] && a.proj.levels.len() == 3 && a.proj.nwlinks.len() == 1 && a.dirty),
        Check("the buttons for the model are at hand", |a, _| a.tab == Tab::Insert),
        // a second time: it gets a name of its own and lies on the first
        Do(|a| a.import_nwd_path(&example_file())),
        Until("the same file is read once more", |a, _| a.nwin.dialog.is_some()),
        Wait(8),
        Check("a second model goes where the first is", |a, _| a.nwin.dialog.as_ref().is_some_and(|d| d.place == crate::nwimport::Place::Same)),
        Do(|a| {
            // as a new project this time
            if let Some(d) = &mut a.nwin.dialog {
                d.fresh = true;
                d.place = crate::nwimport::Place::Origin;
            }
            a.dirty = false;
        }),
        Wait(4),
        Click(Target::Mark("nwd_ok_count")),
        Until("it becomes a project with its quantities open", |a, _| a.nw.scene(0).is_some() && a.nwui.open && a.nwui.tab == 1),
        Wait(12),
        Check("the project has the levels of the file", |a, _| {
            let l: Vec<f32> = a.proj.levels.iter().map(|l| l.elev).collect();
            l == [0.0, 4000.0, 8000.0] && a.proj.elements.is_empty() && a.proj.nwlinks.len() == 1
        }),
        Check("both views show the whole model", |a, _| {
            let Some((lo, hi)) = a.nw_bounds_plan() else { return false };
            let (p, q) = (a.plan_cam.w2s(a.plan_rect, lo), a.plan_cam.w2s(a.plan_rect, hi));
            a.plan_rect.contains(p) && a.plan_rect.contains(q) && a.all_levels_3d
        }),
        Check("the roof is off, as it was in the file", |a, _| shown(a, Nw::Roof) == 0 && shown(a, Nw::Wall) == 20),
        // "Open" asks about unsaved changes before the file is picked: not once more
        Do(|a| {
            a.nwui.open = false;
            a.dirty = true;
            a.load_from(&example_file());
        }),
        Until("a model picked with 'Open' is read", |a, _| a.nwin.dialog.is_some()),
        Wait(6),
        Check("it becomes a project of its own, without asking twice", |a, _| a.nwin.agreed && a.nwin.dialog.as_ref().is_some_and(|d| d.fresh)),
        Click(Target::Mark("nwd_ok")),
        Until("the model opens", |a, _| a.nw.scene(0).is_some() && a.nwin.dialog.is_none()),
        Wait(8),
        Check("and the next import asks again", |a, _| !a.nwin.agreed && a.proj.nwlinks.len() == 1),
    ];
    settle(&mut v);
    v
}

/// Pointing, clicking, hiding and showing again.
fn pick_script() -> Vec<Step> {
    use Step::*;
    use Target::W;
    let mut v = from_library();
    v.extend([
        Check("the model has all its elements", |a, _| all_shown(a) == 228),
        // the main duct in the corridor, between the sprinkler pipes that cross it
        Hover(W(8000.0, 6700.0)),
        Wait(8),
        Check("the plan tells what is under the pointer", |a, _| {
            let ok = hover_kind(a) == Some(Nw::Duct);
            if !ok {
                let at = a.plan_cam.w2s(a.plan_rect, p2(8000.0, 6700.0));
                eprintln!("  own {:?} nwd {:?} kind {:?} at {at:?} in {:?} elements {}", a.hover, a.nwv.hover, hover_kind(a), a.plan_rect, a.proj.elements.len());
            }
            ok
        }),
        Click(W(8000.0, 6700.0)),
        Wait(6),
        Check("a click selects the duct", |a, _| picked(a, Nw::Duct) == 1),
        Check("the properties of the file are shown", |a, _| a.marks.contains_key("nwd_prop_tree")),
        Click(Target::Mark("nwd_prop_tree")),
        Wait(10),
        Check("'In tree' opens the tree at the duct", |a, _| a.nwui.open && a.nwui.tab == 0),
        Do(|a| a.nwui.open = false),
        Wait(4),
        Do(|a| a.run(Action::Cmd(Cmd::SelectSame))),
        Wait(6),
        Check("'Select same' takes all ducts of this type and size", |a, _| picked(a, Nw::Duct) == 4),
        Do(|a| a.run(Action::Cmd(Cmd::HideSel))),
        Wait(6),
        Check("hiding takes them out of sight", |a, _| shown(a, Nw::Duct) == 19 && a.nwv.sel.is_empty() && a.nw.hides_for_now()),
        Hover(W(8000.0, 6700.0)),
        Wait(8),
        Check("what is hidden can't be picked", |a, _| hover_kind(a) != Some(Nw::Duct)),
        Do(|a| a.nw.show_again()),
        Wait(6),
        Check("and all comes back", |a, _| all_shown(a) == 228 && !a.nw.hides_for_now()),
        // a rectangle drawn from left to right takes what lies inside (it starts beside the
        // building, but not on the line between the views)
        Drag(W(-400.0, -600.0), W(7500.0, 4600.0)),
        Wait(8),
        Check("a rectangle selects what lies in it", |a, _| {
            let ok = a.nwv.sel.len() > 8 && a.nwv.sel.iter().all(|p| a.nw_item(*p).is_some_and(|(s, i)| s.boxes[i].1[0] <= 7600.0 && s.boxes[i].1[1] <= 4700.0));
            if !ok {
                let (p, q) = (a.plan_cam.w2s(a.plan_rect, p2(-400.0, -600.0)), a.plan_cam.w2s(a.plan_rect, p2(7500.0, 4600.0)));
                eprintln!("  {} picked, own {}, from {p:?} to {q:?} in {:?}, status {}", a.nwv.sel.len(), a.sel.len(), a.plan_rect, a.status);
            }
            ok
        }),
        Key(egui::Key::Escape),
        Wait(6),
        Check("Esc clears the selection", |a, _| a.nwv.sel.is_empty()),
        Click(W(20_000.0, 9600.0)),
        Wait(6),
        Check("the air handling unit can be clicked through the lines above it", |a, _| picked(a, Nw::Equip) == 1 || picked(a, Nw::Duct) == 1),
        Do(|a| {
            // the unit itself, by its mark
            let Some(s) = a.nw.scene(0).cloned() else { return };
            let Some(i) = s.file.info.items.iter().position(|it| s.file.text(it.mark) == "AHU-1") else { return };
            a.nw_click(Some((0, i as u32)), Default::default());
            a.nw_zoom_to((0, i as u32));
        }),
        Wait(12),
        Check("'Go to' brings it into the middle of both views", |a, _| picked(a, Nw::Equip) == 1 && a.plan_cam.center.dist(p2(20_000.0, 9990.0)) < 60.0),
    ]);
    settle(&mut v);
    v
}

/// Counting for the bill of materials.
fn bom_script() -> Vec<Step> {
    use Step::*;
    let mut v = from_library();
    v.extend([
        Do(|a| a.run(Action::Cmd(Cmd::NwdModel(1)))),
        Wait(10),
        Check("nothing is in the BOM yet", |a, _| a.proj.cad_qty.is_empty()),
        Do(|a| a.bom_draft_make()),
        Check("a BOM draft says where the model's quantities come from", |a, _| a.proj.bom_draft.is_none() && a.aibom.error.as_ref().is_some_and(|e| e.contains("NWD"))),
        Do(|a| a.aibom.error = None),
        Click(Target::Mark("nwd_find")),
        Text("800"),
        Wait(8),
        Click(Target::Mark("nwd_tick0")),
        Wait(8),
        Check("a tick lists the ducts of this size in m²", |a, _| a.proj.cad_qty.len() == 1 && close(in_bom(a, "800×400"), 48.72) && a.proj.cad_qty[0].unit == "m²"),
        Click(Target::Mark("nwd_row0")),
        Wait(8),
        Check("clicking the name selects them in the views", |a, _| picked(a, Nw::Duct) == 4),
        Click(Target::Mark("nwd_item")),
        Ctrl(egui::Key::A),
        Text("Main duct"),
        Wait(6),
        Check("it can have a name of its own in the BOM", |a, _| a.proj.cad_qty.len() == 1 && a.proj.cad_qty[0].item == "Main duct"),
        Click(Target::Mark("nwd_tick0")),
        Wait(6),
        Check("without the tick it is gone", |a, _| a.proj.cad_qty.is_empty() && in_bom(a, "800×400") == 0.0),
        Do(|a| a.nwui.find.clear()),
        Wait(6),
        Click(Target::Mark("nwd_tick_all")),
        Wait(8),
        Check("one tick lists everything, level by level", |a, _| {
            let ok = [("600×400", 60.0), ("500×300", 71.28), ("Ø250", 25.84 + 11.0), ("Ø100", 53.7), ("Ø50", 17.4), ("Ø25", 108.6), ("300×100", 42.0)].iter().all(|(s, want)| {
                let got = in_bom(a, s);
                // the ends of round ducts carry their size too
                let ok = close(got, *want);
                if !ok {
                    eprintln!("  {s}: {got} instead of {want}");
                }
                ok
            });
            ok && a.proj.cad_qty.iter().any(|q| q.level == 1)
        }),
        Check("each has a price key of its own", |a, _| {
            let rows = schedule::build(Sched::Bom, &a.proj, &a.joins, None).rows;
            let mut keys: Vec<String> = rows.iter().filter_map(|r| r.price.as_ref()).map(|p| p.0.clone()).collect();
            let n = keys.len();
            keys.sort();
            keys.dedup();
            let ok = n > 20 && keys.len() == n && keys.iter().all(|k| k.starts_with(nwqty::PRICE));
            if !ok {
                eprintln!("  {n} rows, {} keys: {:?}", keys.len(), keys.iter().filter(|k| !k.starts_with(nwqty::PRICE)).take(5).collect::<Vec<_>>());
            }
            ok
        }),
        Do(|a| {
            // prices count
            let keys: Vec<String> = schedule::build(Sched::Bom, &a.proj, &a.joins, None).rows.iter().filter_map(|r| r.price.as_ref()).map(|p| p.0.clone()).collect();
            for k in keys {
                a.proj.prices.insert(k, 1000.0);
            }
            a.changed();
        }),
        Click(Target::Mark("nwd_bom")),
        Wait(10),
        Check("the BOM opens beside it", |a, _| a.schedule == Some(Sched::Bom)),
        Check("the project can be saved and opened with its model", |a, _| {
            let Ok(text) = serde_json::to_string(&a.proj) else { return false };
            let Ok(p) = serde_json::from_str::<Project>(&text) else { return false };
            p.nwlinks == a.proj.nwlinks && p.cad_qty.len() == a.proj.cad_qty.len() && crate::examples::builtin(p.nwlinks[0].path.trim_start_matches(crate::underlay::BUILTIN)).is_some()
        }),
        Do(|a| a.nwui.open = false),
    ]);
    settle(&mut v);
    v
}

/// Elements of the model become elements of the project, and back.
fn build_script() -> Vec<Step> {
    use Step::*;
    let mut v = from_library();
    v.extend([
        Do(|a| {
            a.open_nwd(1);
            // the pipes are in the BOM from the model
            let Some(s) = a.nw.scene(0).cloned() else { return };
            let rows = nwqty::rows(&s, &a.proj.levels, false, false);
            let sets = rows.into_iter().filter(|r| r.kind == Nw::Pipe).map(|r| { let to = (Unit::M, r.title(), r.spec.clone()); (r, Some(to)) }).collect();
            let name = a.proj.nwlinks[0].name.clone();
            a.nw_qty_set(&name, sets);
            a.open_nwd(2);
        }),
        Wait(10),
        Check("the pipes are counted from the model", |a, _| close(in_bom(a, "Ø100"), 53.7) && close(in_bom(a, "Ø25"), 108.6)),
        Click(Target::Mark("nwd_build")),
        Wait(20),
        Check("ducts, pipes, walls and the rest become elements", |a, s| {
            s.clear();
            s.push(a.proj.elements.len() as f64);
            let t = Totals::of(&a.proj, None);
            let ok = close(t.wall_m, 277.0) && close(t.duct_m, 120.7) && close(t.pipe_m, 134.8) && (t.doors, t.windows, t.columns, t.terminals) == (13, 12, 16, 17);
            if !ok {
                eprintln!("  {t:?}");
            }
            ok
        }),
        Check("they are no longer shown twice", |a, _| (shown(a, Nw::Duct), shown(a, Nw::Wall), shown(a, Nw::Door), shown(a, Nw::DuctFitting)) == (4, 0, 0, 8)),
        Check("and not counted twice: the model keeps its risers", |a, _| {
            // Ø100: 7.7 m of riser; Ø50: 2 × 7.2 m; Ø25: 24 × 0.95 m
            let ok = close(in_bom(a, "Ø100"), 7.7) && close(in_bom(a, "Ø50"), 14.4) && close(in_bom(a, "Ø25"), 22.8);
            if !ok {
                eprintln!("  {} {} {}", in_bom(a, "Ø100"), in_bom(a, "Ø50"), in_bom(a, "Ø25"));
            }
            ok
        }),
        Check("ducts meet where the fittings were", |a, _| a.joins.fittings.len() >= 4),
        Click(Target::Mark("nwd_build")),
        Wait(10),
        Check("building again adds nothing", |a, s| a.proj.elements.len() as f64 == s[0]),
        Ctrl(egui::Key::Z),
        Wait(10),
        Check("Ctrl+Z brings the model back as it was", |a, _| a.proj.elements.is_empty() && all_shown(a) == 228),
        Check("with its quantities", |a, _| close(in_bom(a, "Ø100"), 53.7)),
        Do(|a| a.redo()),
        Wait(10),
        Check("redo builds again", |a, s| a.proj.elements.len() as f64 == s[0] && shown(a, Nw::Wall) == 0),
        Do(|a| {
            a.nwui.open = false;
            a.sel.clear();
        }),
    ]);
    settle(&mut v);
    v
}

/// The tree: searching, selecting, switching parts off.
fn tree_script() -> Vec<Step> {
    use Step::*;
    let mut v = from_library();
    v.extend([
        Do(|a| a.run(Action::Cmd(Cmd::NwdModel(0)))),
        Wait(10),
        Click(Target::Mark("nwd_search")),
        Text("LP-2"),
        Wait(8),
        Click(Target::Mark("nwd_select_found")),
        Wait(6),
        Check("the search finds a panel by its mark", |a, _| picked(a, Nw::Panel) == 1),
        Click(Target::Mark("nwd_goto")),
        Wait(10),
        Check("'Go to' changes to the plan of its storey", |a, _| a.level() == 1 && a.plan_cam.center.dist(p2(23_725.0, 5550.0)) < 60.0),
        Click(Target::Mark("nwd_only")),
        Wait(8),
        Check("'Show only these' leaves nothing else", |a, _| all_shown(a) == 1),
        Click(Target::Mark("nwd_again")),
        Wait(8),
        Check("'Show all again' brings the rest back", |a, _| all_shown(a) == 228),
        Do(|a| a.nwui.search.clear()),
        Wait(8),
        // the first line is the file of the architects
        Click(Target::Mark("nwd_line0")),
        Wait(8),
        Check("a line selects all that is in it", |a, _| a.nwv.sel.len() == 63 && picked(a, Nw::Duct) == -1),
        Do(|a| {
            // its tick
            let Some(s) = a.nw.scene(0).cloned() else { return };
            let n = s.file.m.children(0).next().unwrap_or(0);
            a.proj.nwlinks[0].show_node(&s.file, n, false);
        }),
        Wait(8),
        Check("switched off, the building is gone and the services stay", |a, _| (shown(a, Nw::Wall), shown(a, Nw::Column), shown(a, Nw::Duct), shown(a, Nw::Pipe)) == (0, 0, 23, 56)),
        Do(|a| {
            // one part of it on again: the walls of the first storey
            let Some(s) = a.nw.scene(0).cloned() else { return };
            let f = &s.file;
            let first = |n: u32| f.m.children(n).next().unwrap_or(0);
            let walls = f.m.children(first(first(0))).find(|n| f.items_in(*n).any(|i| f.info.items[i].kind == Nw::Wall)).unwrap_or(0);
            a.proj.nwlinks[0].show_node(f, walls, true);
        }),
        Wait(8),
        Check("a part of it can come back alone", |a, _| (shown(a, Nw::Wall), shown(a, Nw::Door), shown(a, Nw::Column), shown(a, Nw::Duct)) == (10, 0, 0, 23)),
        Do(|a| {
            a.proj.nwlinks[0].hidden.retain(|h| h.starts_with("kind:"));
            a.nwv.sel.clear();
        }),
        Wait(8),
        Check("all is on again", |a, _| shown(a, Nw::Wall) == 20 && shown(a, Nw::Column) == 16),
    ]);
    settle(&mut v);
    v
}

/// Settings of the link, and taking it out.
fn link_script() -> Vec<Step> {
    use Step::*;
    let mut v = from_library();
    v.extend([
        Do(|a| {
            a.open_nwd(1);
            let Some(s) = a.nw.scene(0).cloned() else { return };
            let sets = nwqty::rows(&s, &a.proj.levels, false, false).into_iter().filter(|r| r.kind == Nw::Tray).map(|r| { let to = (Unit::M, r.title(), r.spec.clone()); (r, Some(to)) }).collect();
            let name = a.proj.nwlinks[0].name.clone();
            a.nw_qty_set(&name, sets);
            a.open_nwd(3);
        }),
        Wait(10),
        Click(Target::Mark("nwd_visible")),
        Wait(8),
        Check("the model can be switched off", |a, _| !a.proj.nwlinks[0].visible && a.nw_bounds_plan().is_none()),
        Click(Target::Mark("nwd_visible")),
        Wait(8),
        Check("and on", |a, _| a.proj.nwlinks[0].visible && a.nw_bounds_plan().is_some()),
        Click(Target::Mark("nwd_kind0")),
        Wait(8),
        Check("a kind can be switched off", |a, _| all_shown(a) < 228),
        Click(Target::Mark("nwd_kind0")),
        Wait(8),
        Check("and on again", |a, _| all_shown(a) == 228),
        Do(|a| a.proj.nwlinks[0].offset = [10_000.0, 5000.0, 0.0]),
        Wait(8),
        Check("moving the link moves the model", |a, _| a.nw_bounds_plan().is_some_and(|(lo, _)| lo.x > 9000.0 && lo.y > 4000.0)),
        Do(|a| {
            a.proj.nwlinks[0].offset = [0.0; 3];
            a.proj.nwlinks[0].rot_deg = 90.0;
        }),
        Wait(8),
        Check("and so does turning it", |a, _| a.nw_bounds_plan().is_some_and(|(lo, hi)| hi.y - lo.y > hi.x - lo.x)),
        Do(|a| {
            a.proj.nwlinks[0].rot_deg = 0.0;
            a.nwd_show(0, true);
        }),
        Wait(8),
        Check("its quantity is in the BOM", |a, _| close(in_bom(a, "300×100"), 42.0)),
        Click(Target::Mark("nwd_remove")),
        Wait(8),
        Check("removing the link takes its quantities along", |a, _| a.proj.nwlinks.is_empty() && a.proj.cad_qty.is_empty() && a.nw.scene(0).is_none()),
        Check("the window offers to import another one", |a, _| a.nwui.open && a.marks.contains_key("nwd_import_here")),
    ]);
    settle(&mut v);
    v
}

/// Files that are no models get a plain answer, and nothing else happens.
fn bad_script() -> Vec<Step> {
    use Step::*;
    let mut v = vec![
        Wait(20),
        Do(|a| a.import_nwd_bytes("notes.nwd", None, b"just some text, not a model".to_vec())),
        Until("the dialog answers", |a, _| a.nwin.dialog.is_some()),
        Wait(6),
        Check("a file that is no NWD is refused in plain words", |a, _| a.nwin.dialog.as_ref().is_some_and(|d| d.result.as_ref().is_err_and(|e| e.len() > 10))),
        Click(Target::Mark("nwd_close")),
        Wait(6),
        Check("and the project is as it was", |a, _| a.nwin.dialog.is_none() && a.proj.nwlinks.is_empty() && a.proj.elements.len() > 100),
        Do(|a| {
            let mut b = crate::nwsample::coordination(is_english());
            b.truncate(b.len() / 2);
            a.import_nwd_bytes("half.nwd", None, b);
        }),
        Until("the dialog answers again", |a, _| a.nwin.dialog.is_some()),
        Wait(6),
        Check("half a file is refused too", |a, _| a.nwin.dialog.as_ref().is_some_and(|d| d.result.is_err())),
    ];
    settle(&mut v);
    v
}
