//! 5B V8: the heatmap's values are the calculations' own, element by element. Expected
//! numbers are worked out by hand in the comments.

use super::*;
use crate::i18n::t;
use crate::model::{p2, DuctSys, EquipType, Kind, PipeSys, Project, TraySys, WallType};
use crate::view3d::{heatmap_color, Face, HeatmapMode};

fn headless() -> App {
    let cc = eframe::CreationContext::_new_kittest(eframe::egui::Context::default());
    App::new(&cc, Some("x.png".into()), None, None)
}

fn app_with(p: Project) -> App {
    let mut app = headless();
    app.replace_project(p, None);
    app
}

/// The colour rule: 0.66 of the scale at the limit, red over it, else the largest shown.
#[test]
fn v8_colour_rule() {
    let h = |v, limit| Heat { v, limit, text: String::new() };
    // 0.66 x 2.5 / 8.0 = 0.20625
    assert_eq!(heat_colour(&h(2.5, Some(8.0)), 0.0), heatmap_color(0.20625));
    assert_eq!(heat_colour(&h(8.0, Some(8.0)), 0.0), heatmap_color(0.66), "at the limit is not over");
    assert_eq!(heat_colour(&h(8.01, Some(8.0)), 0.0), RED);
    // without a limit: 560,000 / 5,600,000 = 0.1 of the way from blue to amber (0.66), 0.066
    // (review later 2: the top of a scale without a limit is not the red of over a limit)
    assert_eq!(heat_colour(&h(560_000.0, None), 5_600_000.0), heatmap_color(0.066));
    assert_eq!(RED, Color32::from_rgb(0xEF, 0x44, 0x44));
    assert_eq!(GREY, Color32::from_rgb(0xB8, 0xBE, 0xC6));
}

/// test 13: the duct velocities are the airflow's. In the sample's first floor the first
/// piece of the main (800 x 400) carries 18,000 m³/h: 18000/3600 = 5 m³/s over 0.32 m² =
/// 15.625 m/s, over 8.0; a drop of 250 x 200 carries 450: 0.125 / 0.05 = 2.5 m/s.
#[test]
fn v8_duct_velocity_is_the_airflow() {
    let mut p = crate::sample::sample_project();
    // a duct with no diffuser beyond it
    let lone = p.add(0, Kind::Duct { a: p2(-50_000.0, -50_000.0), b: p2(-45_000.0, -50_000.0), w: 300.0, h: 200.0, z: 2800.0, sys: DuctSys::Supply });
    let mut app = app_with(p);
    let hm = heat_values(&mut app, HeatmapMode::DuctVelocity);
    let air = app.airflow();
    assert!(air.ducts.len() > 50);
    for d in &air.ducts {
        match hm.values.get(&d.id) {
            Some(h) => {
                assert_eq!(h.v, d.v, "duct {}", d.id);
                assert_eq!(h.limit, Some(8.0));
            }
            None => assert!(hm.none.contains_key(&d.id) && (d.state == crate::airflow::State::NoAir || !d.measured() || !d.v.is_finite()), "duct {}", d.id),
        }
    }
    let duct = |w: f32, h: f32, flow: f64| air.ducts.iter().find(|d| d.w == w && d.h == h && (d.flow - flow).abs() < 1.0).unwrap().id;
    let main = &hm.values[&duct(800.0, 400.0, 18_000.0)];
    assert!((main.v - 15.625).abs() < 1e-3, "{}", main.v);
    assert_eq!(heat_colour(main, 0.0), RED);
    let drop = &hm.values[&duct(250.0, 200.0, 450.0)];
    assert!((drop.v - 2.5).abs() < 1e-3, "{}", drop.v);
    assert!(drop.text.contains("2.50 m/s") && drop.text.contains("8.00") && drop.text.contains(t("설정값", "setting")), "{}", drop.text);
    assert!(hm.none.contains_key(&lone), "a duct without air has no value");
    assert_eq!(hm.scale, Scale::Limit(8.0));
    assert!(hm.note.contains(t("설정값", "setting")));
    // friction: the airflow's r, limit r_max 1.5
    let hf = heat_values(&mut app, HeatmapMode::DuctFriction);
    for d in air.ducts.iter().filter(|d| hf.values.contains_key(&d.id)) {
        assert_eq!(hf.values[&d.id].v, d.r);
    }
    assert_eq!(hf.scale, Scale::Limit(1.5));
}

/// test 14: a pipe's velocity is the hydronic check's, for a pipe with a flow tag only.
/// DN50 steel is 60.5 x 3.65 (KS D 3507 in mepdim): bore 53.2 mm, 0.0022229 m²;
/// 131.9 LPM = 0.00219833 m³/s: 0.98896 m/s (the rule's 1.120 took a 50 mm bore).
#[test]
fn v8_pipe_velocity_is_the_hydronic_check() {
    let mut p = Project::blank();
    let tagged = p.add(0, Kind::Pipe { a: p2(0.0, 0.0), b: p2(10_000.0, 0.0), dia: 50.0, z: 2800.0, sys: PipeSys::HwSupply });
    p.get_mut(tagged).unwrap().note = "Q=131.9LPM".into();
    let plain = p.add(0, Kind::Pipe { a: p2(0.0, 5000.0), b: p2(10_000.0, 5000.0), dia: 50.0, z: 2800.0, sys: PipeSys::HwSupply });
    let fire = p.add(0, Kind::Pipe { a: p2(0.0, 9000.0), b: p2(10_000.0, 9000.0), dia: 50.0, z: 2800.0, sys: PipeSys::Fire });
    let mut app = app_with(p);
    let hm = heat_values(&mut app, HeatmapMode::PipeVelocity);
    let rep = crate::mepeng::analyze_hydronics(&app.proj, &crate::mepeng::HydronicConfig::default());
    let row = rep.rows.iter().find(|r| r.id == tagged).unwrap();
    let h = &hm.values[&tagged];
    assert_eq!(h.v, row.velocity_ms as f64);
    assert!((h.v - 0.98896).abs() < 5e-4, "{}", h.v);
    // the setting is an f32
    assert_eq!(h.limit, Some(1.8f32 as f64));
    assert_eq!(heat_colour(h, 0.0), heatmap_color((0.66 * h.v / (1.8f32 as f64)) as f32));
    assert!(!hm.values.contains_key(&plain) && hm.none.contains_key(&plain));
    assert_eq!(hm.none[&fire], t("소화배관은 평가 안 함", "Fire pipes are not judged"));
    let hf = heat_values(&mut app, HeatmapMode::PipeFriction);
    assert_eq!(hf.values[&tagged].v, row.friction_pa_m as f64);
    assert_eq!(hf.scale, Scale::Limit(350.0));
}

/// EP-1 with a 120 m power tray (AHU-1 11 kW at its end, AHU-3 2 kW half way), a 10 m
/// power tray the other way (AHU-2 2 kW), a communication tray, and a power tray no panel
/// reaches (the case of tests4c/w6).
fn tray_case() -> (Project, u64, u64, u64) {
    let mut p = Project::blank();
    let ahu = |p: &mut Project, x: f32, name: &str, note: &str| {
        p.add(0, Kind::Tray { a: p2(x, 0.0), b: p2(x, 1_100.0), w: 150.0, h: 100.0, z: 3650.0, sys: TraySys::Power });
        let id = p.add(0, Kind::Equip { p: p2(x, 1_500.0), w: 600.0, d: 600.0, h: 1600.0, rot: 0.0, et: EquipType::Ahu, name: name.into() });
        p.get_mut(id).unwrap().note = note.into();
    };
    p.add(0, Kind::Panel { p: p2(0.0, 0.0), w: 600.0, d: 300.0, h: 1800.0, rot: 0.0, name: "EP-1".into() });
    let tray = p.add(0, Kind::Tray { a: p2(0.0, 0.0), b: p2(120_000.0, 0.0), w: 300.0, h: 100.0, z: 3650.0, sys: TraySys::Power });
    p.add(0, Kind::Tray { a: p2(0.0, 0.0), b: p2(-10_000.0, 0.0), w: 300.0, h: 100.0, z: 3650.0, sys: TraySys::Power });
    let comm = p.add(0, Kind::Tray { a: p2(0.0, 6_000.0), b: p2(20_000.0, 6_000.0), w: 200.0, h: 100.0, z: 3600.0, sys: TraySys::Comm });
    let apart = p.add(0, Kind::Tray { a: p2(0.0, 40_000.0), b: p2(10_000.0, 40_000.0), w: 300.0, h: 100.0, z: 3650.0, sys: TraySys::Power });
    ahu(&mut p, 120_000.0, "AHU-1", "KW=11 V=380 PH=3 PF=0.85");
    ahu(&mut p, 60_000.0, "AHU-3", "KW=2 V=380 PH=3 PF=0.85");
    ahu(&mut p, -10_000.0, "AHU-2", "KW=2 V=380 PH=3 PF=0.85");
    (p, tray, comm, apart)
}

/// test 15 (work order 1.4): a tray's value is the total drop of the worst KEC circuit on
/// it, judged by that circuit's limit; no 63 A assumption. Others are grey and say why.
#[test]
fn v8_tray_drop_is_the_kec_circuit() {
    let (p, tray, comm, apart) = tray_case();
    let kec = crate::kecpanel::evaluate_kec_project(&p, None);
    let mut app = app_with(p);
    let hm = heat_values(&mut app, HeatmapMode::VoltageDrop);
    // the circuits of the KEC report, tray by tray: the largest total / limit
    let all = crate::mepeng::tray_circuits(&kec);
    assert!(all.len() >= 2);
    for (id, cs) in &all {
        let w = cs.iter().fold(None::<&crate::mepeng::TrayCircuit>, |b, c| match b {
            Some(b) if b.total_drop_pct / b.limit_pct >= c.total_drop_pct / c.limit_pct => Some(b),
            _ => Some(c),
        }).unwrap();
        let h = &hm.values[id];
        assert_eq!((h.v, h.limit), (w.total_drop_pct as f64, Some(w.limit_pct as f64)), "tray {id}");
        assert!(h.text.contains(&w.name) && h.text.contains(&format!("{:.2}%", w.total_drop_pct)), "{}", h.text);
    }
    assert!(hm.values[&tray].text.contains("AHU-1"), "{}", hm.values[&tray].text);
    assert_eq!(hm.none[&comm], crate::mepeng::TRAY_DROP_NOT_APPLICABLE);
    assert_eq!(hm.none[&apart], crate::mepeng::TRAY_NO_CIRCUIT);
    assert_eq!(hm.scale, Scale::Each);
    assert!(!hm.note.contains("63 A"));
}

fn duct(p: &mut Project, level: usize, y: f32, len: f32) -> u64 {
    p.add(level, Kind::Duct { a: p2(0.0, y), b: p2(len, y), w: 400.0, h: 300.0, z: 2800.0, sys: DuctSys::Supply })
}

/// test 16: the cost of a duct is the BOM's amount; a new price makes a new picture; a
/// pipe without a price is grey. 2 x (0.4 + 0.3) x 8 = 11.2 m²: x 50,000 = 560,000,
/// x 60,000 = 672,000.
#[test]
fn v8_cost_is_the_bom() {
    let mut p = Project::blank();
    let d = duct(&mut p, 0, 0.0, 8000.0);
    let pipe = p.add(0, Kind::Pipe { a: p2(0.0, 3000.0), b: p2(5000.0, 3000.0), dia: 50.0, z: 2800.0, sys: PipeSys::HwSupply });
    p.prices.insert("duct:400x300".into(), 50_000.0);
    let mut app = app_with(p);
    app.ensure_joins();
    let bom = |app: &App| crate::schedule::build(crate::schedule::Sched::Bom, &app.proj, &app.joins, None);
    let hm = heat_values(&mut app, HeatmapMode::Cost);
    assert_eq!(hm.values[&d].v, 560_000.0);
    let row = bom(&app).rows.into_iter().find(|r| r.ids == vec![d]).unwrap();
    assert_eq!(row.price, Some(("duct:400x300".to_string(), 11.2f32 as f64)));
    assert_eq!(bom(&app).amount, 560_000.0);
    assert!(hm.none[&pipe].contains(t("단가 없음", "No unit price")));
    app.heatmap_mode = HeatmapMode::Cost;
    let k1 = app.shown_faces().0;
    app.proj.prices.insert("duct:400x300".into(), 60_000.0);
    let k2 = app.shown_faces().0;
    assert_ne!(k1, k2, "a new price, a new picture");
    assert_eq!(app.heat_map().unwrap().values[&d].v, 672_000.0);
    assert_eq!(bom(&app).amount, 672_000.0);
    // the legend counts the pipe as without a price
    assert_eq!((app.shown3d_info.heat.none, app.shown3d_info.heat.judged), (1, 2));
}

/// test 17: the scale is the largest value shown: 1F 560,000, 2F 80 m = 5,600,000, 1F only.
#[test]
fn v8_scale_by_what_is_shown() {
    let mut p = Project::blank();
    duct(&mut p, 0, 0.0, 8000.0);
    duct(&mut p, 1, 0.0, 80_000.0);
    p.prices.insert("duct:400x300".into(), 50_000.0);
    let mut app = app_with(p);
    app.all_levels_3d = false;
    app.heatmap_mode = HeatmapMode::Cost;
    app.shown_faces();
    assert_eq!(app.level(), 0);
    assert_eq!(app.shown3d_info.heat.max, 560_000.0);
    app.all_levels_3d = true;
    app.shown_faces();
    assert_eq!(app.shown3d_info.heat.max, 5_600_000.0);
}

/// The judged elements without a value are grey; the others pale; the values coloured.
#[test]
fn v8_grey_and_pale() {
    let mut hm = HeatMap { mode: HeatmapMode::Cost, ..Default::default() };
    hm.values.insert(1, Heat { v: 10.0, limit: None, text: String::new() });
    hm.values.insert(2, Heat { v: 5.0, limit: None, text: String::new() });
    hm.none.insert(3, "x".into());
    let face = |id: u64| Face { pts: vec![], n: crate::view3d::v3(0.0, 0.0, 1.0), color: Color32::from_rgb(0, 100, 200), edge: Color32::BLACK, edges: 0, id, alpha: 255, lines: None, solid: 0, cut: false };
    let mut faces = vec![face(1), face(2), face(2), face(3), face(4), face(0)];
    let s = hm.paint(&mut faces);
    // two values, fewer than 20: the top is the largest; 10 is amber (0.66), 5 half of it
    assert_eq!(s, HeatShown { max: 10.0, top: 10.0, capped: false, over: 0, none: 1, judged: 3 });
    assert_eq!(faces[0].color, heatmap_color(0.66));
    assert_eq!(faces[1].color, heatmap_color(0.33));
    assert_eq!(faces[3].color, GREY);
    // 0 + 255 x 0.75 = 191, 100 + 155 x 0.75 = 216, 200 + 55 x 0.75 = 241
    assert_eq!(faces[4].color, Color32::from_rgb(191, 216, 241));
    assert_eq!(faces[5].color, Color32::from_rgb(191, 216, 241));
    // and its edges: black 0 + 255 x 0.75 = 191
    assert_eq!(faces[4].edge, Color32::from_rgb(191, 191, 191));
    // a judged one: 0.7 of its colour, 0xB8 x 0.7 = 128.8, 0xBE x 0.7 = 133, 0xC6 x 0.7 = 138.6
    assert_eq!(faces[3].edge, Color32::from_rgb(129, 133, 139));
    assert_eq!(hm.tip(3).unwrap(), format!("{}: x", t("값 없음", "No value")));
}

/// The engines are not called before a mode is on.
#[test]
fn v8_nothing_worked_out_while_off() {
    let mut app = app_with(crate::sample::sample_project());
    app.shown_faces();
    assert!(app.air.cache.is_none() && app.heat.is_none());
    app.heatmap_mode = HeatmapMode::DuctVelocity;
    app.shown_faces();
    assert!(app.air.cache.is_some() && app.heat.is_some());
    app.heatmap_mode = HeatmapMode::None;
    app.shown_faces();
    assert!(app.heat.is_none());
}

/// The air limit is a setting the colours read: changing it makes them again.
#[test]
fn v8_limits_are_inputs() {
    let mut app = app_with(crate::sample::sample_project());
    app.heatmap_mode = HeatmapMode::DuctVelocity;
    let k1 = app.shown_faces().0;
    app.air.lim.v_max = 10.0;
    let k2 = app.shown_faces().0;
    assert_ne!(k1, k2);
    assert_eq!(app.heat_map().unwrap().scale, Scale::Limit(10.0));
    app.mepeng.hydro_cfg.max_velocity_ms = 2.0;
    assert_ne!(app.shown_faces().0, k2);
}

/// -new 7: the same number of other hidden elements is another picture.
#[test]
fn v8_hidden_stamp_is_the_ids() {
    let mut p = Project::blank();
    let a = duct(&mut p, 0, 0.0, 1000.0);
    let b = duct(&mut p, 0, 2000.0, 1000.0);
    let mut app = app_with(p);
    app.temp_hidden = [a].into_iter().collect();
    let (sa, ka) = (app.hidden_stamp(), app.faces_3d().0);
    app.temp_hidden = [b].into_iter().collect();
    assert_ne!(app.hidden_stamp(), sa);
    assert_ne!(app.faces_3d().0, ka);
    assert_ne!(app.clash_stamp(), {
        app.temp_hidden = [a].into_iter().collect();
        app.clash_stamp()
    });
}

/// -new 15: tables and price keys write a size alike (333.7 is 334 in both).
#[test]
fn v8_size_text_is_one() {
    use crate::schedule::{price_key, size_text, whole};
    for v in [333.5f32, 334.5, 333.7, 333.2, 400.0] {
        assert_eq!(whole(v).to_string(), format!("{:.0}", v), "{v}");
    }
    assert_eq!(size_text(333.7, 300.0), "334x300");
    let mut p = Project::blank();
    let d = p.add(0, Kind::Duct { a: p2(0.0, 0.0), b: p2(1000.0, 0.0), w: 333.7, h: 300.0, z: 2800.0, sys: DuctSys::Supply });
    let t = p.add(0, Kind::Tray { a: p2(0.0, 900.0), b: p2(1000.0, 900.0), w: 299.6, h: 100.0, z: 3600.0, sys: TraySys::Power });
    let mut app = app_with(p);
    app.ensure_joins();
    for (s, id) in [(crate::schedule::Sched::Ducts, d), (crate::schedule::Sched::Electrical, t)] {
        let tb = crate::schedule::build(s, &app.proj, &app.joins, None);
        let row = tb.rows.iter().find(|r| r.ids.contains(&id)).unwrap();
        assert_eq!(row.price.as_ref().map(|p| p.0.clone()), price_key(app.proj.get(id).unwrap()), "{:?}", row.cells);
    }
}

/// The BOM's wall is its area less the door, as before (one pass for the openings):
/// (5000 x 3000 - 900 x 2100) / 1e6 = 13.11 m².
#[test]
fn v8_wall_quantity() {
    let mut p = Project::blank();
    let w = p.add(0, Kind::Wall { a: p2(0.0, 0.0), b: p2(5000.0, 0.0), t: 200.0, h: 3000.0, wt: WallType::Int200 });
    p.add(0, Kind::Door { host: w, d: 2500.0, w: 900.0, h: 2100.0, flip: false });
    let (key, q) = crate::schedule::element_quantity(&p, p.get(w).unwrap()).unwrap();
    assert_eq!(key, "wall:int200");
    assert!((q - 13.11).abs() < 1e-5, "{q}");
}

/// A pipe whose flow the hydronic check works out from the fixtures of the storey (not a
/// Q= tag) is grey: only tagged pipes are coloured.
#[test]
fn v8_only_tagged_pipes_have_a_value() {
    let mut p = Project::blank();
    let room = p.add(0, Kind::Room { a: p2(0.0, 0.0), b: p2(6000.0, 4000.0), name: "화장실".into(), num: "101".into() });
    p.get_mut(room).unwrap().note = "WC=4 LAV=4".into();
    let cold = p.add(0, Kind::Pipe { a: p2(0.0, 0.0), b: p2(6000.0, 0.0), dia: 50.0, z: 2800.0, sys: PipeSys::ColdWater });
    let tagged = p.add(1, Kind::Pipe { a: p2(0.0, 0.0), b: p2(6000.0, 0.0), dia: 50.0, z: 2800.0, sys: PipeSys::HwSupply });
    p.get_mut(tagged).unwrap().note = "Q=131.9LPM".into();
    let mut app = app_with(p);
    let hm = heat_values(&mut app, HeatmapMode::PipeVelocity);
    let rep = crate::mepeng::analyze_hydronics(&app.proj, &crate::mepeng::HydronicConfig::default());
    let row = rep.rows.iter().find(|r| r.id == cold).expect("the fixtures give the cold water a flow");
    assert!(!row.flow_from_tag && row.velocity_ms > 0.0, "{row:?}");
    assert_eq!(hm.none[&cold], t("유량 표식(Q=) 없음", "No Q= flow tag"));
    assert!(!hm.values.contains_key(&cold));
    assert!(hm.values.contains_key(&tagged));
}

/// Later 2: the top of a scale without a limit. Fewer than 20 values: the largest. From 20:
/// the value at 95 % (the nearest rank, ceil(0.95 n)): 1..20 gives the 19th, 19; 99 values
/// 1..99 and one of 1,000,000,000 give the 95th, 95.
#[test]
fn f_scale_top_at_95() {
    assert_eq!(scale_top(vec![]), (0.0, false));
    assert_eq!(scale_top((1..=19).map(f64::from).collect()), (19.0, false));
    assert_eq!(scale_top((1..=20).rev().map(f64::from).collect()), (19.0, true));
    let mut v: Vec<f64> = (1..=99).map(f64::from).collect();
    v.push(1e9);
    assert_eq!(scale_top(v), (95.0, true));
}

/// Later 2: one large value does not make the rest blue, and the top is not the red of
/// "over the limit". 24 ducts priced at 50,000 per m²: 23 of 8 m (560,000) and one of
/// 800 m (56,000,000). The top is the 23rd of 24 (ceil 22.8): 560,000, so those are
/// amber, and so is the big one (over the top, no redder); the legend says "or more".
#[test]
fn f_one_big_value_does_not_make_the_rest_blue() {
    let mut p = Project::blank();
    let small: Vec<u64> = (0..23).map(|i| duct(&mut p, 0, i as f32 * 1000.0, 8000.0)).collect();
    let big = duct(&mut p, 0, 50_000.0, 800_000.0);
    p.prices.insert("duct:400x300".into(), 50_000.0);
    let mut app = app_with(p);
    app.all_levels_3d = true;
    app.heatmap_mode = HeatmapMode::Cost;
    let (_, faces) = app.shown_faces();
    let s = app.shown3d_info.heat;
    assert_eq!((s.max, s.top, s.capped), (56_000_000.0, 560_000.0, true));
    let colour = |id: u64| faces.iter().find(|f| f.id == id).unwrap().color;
    assert_eq!(colour(small[0]), heatmap_color(0.66));
    assert_eq!(colour(big), heatmap_color(0.66));
    assert_ne!(colour(big), RED);
    let hm = app.heat_map().unwrap();
    let (_, _, ticks) = legend_text(&hm, s, false);
    assert_eq!(ticks.last().unwrap(), &(1.0, format!("{} {}", crate::schedule::won(560_000.0), t("이상", "or more"))));
    // the bar has no red without a limit; with one the last third is red
    assert!((0..24).all(|i| bar_colour(Scale::Max, i as f32 / 24.0, (i + 1) as f32 / 24.0) != RED));
    assert_eq!(bar_colour(Scale::Limit(1.0), 0.7, 0.75), RED);
}

/// Mutant 123: the colours are scaled by what is shown. 1F 560,000 shown alone is the top
/// (amber); with 2F's 5,600,000 shown it is 0.1 of it, 0.066.
#[test]
fn f_colours_scaled_by_what_is_shown() {
    let mut p = Project::blank();
    let one = duct(&mut p, 0, 0.0, 8000.0);
    duct(&mut p, 1, 0.0, 80_000.0);
    p.prices.insert("duct:400x300".into(), 50_000.0);
    let mut app = app_with(p);
    app.heatmap_mode = HeatmapMode::Cost;
    app.all_levels_3d = false;
    let (_, faces) = app.shown_faces();
    assert_eq!(faces.iter().find(|f| f.id == one).unwrap().color, heatmap_color(0.66));
    app.all_levels_3d = true;
    let (_, faces) = app.shown_faces();
    assert_eq!(faces.iter().find(|f| f.id == one).unwrap().color, heatmap_color(0.066));
}

/// Later 3: a value that is not a number is grey and counted as without a value.
#[test]
fn f_not_a_number_is_grey() {
    let h = |v, limit| Heat { v, limit, text: String::new() };
    for v in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        assert_eq!(heat_colour(&h(v, None), 10.0), GREY);
        assert_eq!(heat_colour(&h(v, Some(1.0)), 10.0), GREY);
    }
    assert_eq!(heat_colour(&h(1.0, Some(f64::NAN)), 10.0), GREY);
    let mut hm = HeatMap { mode: HeatmapMode::EmbodiedCarbon, ..Default::default() };
    hm.values.insert(1, Heat { v: f64::NAN, limit: None, text: "x".into() });
    hm.values.insert(2, Heat { v: 4.0, limit: None, text: "y".into() });
    let face = |id: u64| Face { pts: vec![], n: crate::view3d::v3(0.0, 0.0, 1.0), color: Color32::from_rgb(0, 100, 200), edge: Color32::BLACK, edges: 0, id, alpha: 255, lines: None, solid: 0, cut: false };
    let mut faces = vec![face(1), face(2)];
    let s = hm.paint(&mut faces);
    assert_eq!(s, HeatShown { max: 4.0, top: 4.0, capped: false, over: 0, none: 1, judged: 2 });
    assert_eq!((faces[0].color, faces[1].color), (GREY, heatmap_color(0.66)));
    assert_eq!(hm.tip(1).unwrap(), t("값 없음: 숫자가 아님", "No value: not a number"));
}

/// Mutants 105 and 106, later 1 and 8: the words of the legend, mode by mode.
#[test]
fn f_legend_words() {
    let s = HeatShown { max: 10.0, top: 10.0, capped: false, over: 2, none: 3, judged: 9 };
    let pale = t("옅은 요소: 이 모드가 보지 않는 것", "Pale: not judged by this mode").to_string();
    let over = format!("{} 2{}", t("한도 초과", "Over the limit"), t("개", ""));
    let hm = |mode, scale| HeatMap { mode, scale, note: "N".into(), ..Default::default() };
    // a limit: over, the note, pale
    let (grey, lines, ticks) = legend_text(&hm(HeatmapMode::DuctVelocity, Scale::Limit(8.0)), s, false);
    assert_eq!(grey, format!("{} 3{}", t("값 없음", "No value"), t("개", "")));
    assert_eq!(lines, vec![over.clone(), "N".into(), pale.clone()]);
    assert_eq!(ticks, vec![(0.0, "0".into()), (0.33, "4.00".into()), (0.66, format!("{} 8.00", t("한도", "limit")))]);
    // cost: no over line; unit prices; fittings and risers
    let (grey, lines, ticks) = legend_text(&hm(HeatmapMode::Cost, Scale::Max), s, true);
    assert_eq!(grey, format!("{} 3{}", t("단가 없음", "No unit price"), t("개", "")));
    let fit = t("피팅과 입상 금액은 색에 들어가지 않음", "Fittings and risers are not in the colours").to_string();
    assert_eq!(lines, vec!["N".into(), fit, pale.clone(), t("링크 모델은 평가 안 함", "Linked models are not judged").into()]);
    assert_eq!(ticks, vec![(0.0, "0".into()), (0.5, "5".into()), (1.0, "10".into())]);
    // carbon: no over line either
    let (_, lines, _) = legend_text(&hm(HeatmapMode::EmbodiedCarbon, Scale::Max), s, false);
    assert_eq!(lines, vec!["N".to_string(), pale]);
}

/// Mutants 102 and 104: a unit price of 0 is no price (grey); drain pipes say why.
#[test]
fn f_zero_price_and_drain_reason() {
    let mut p = Project::blank();
    let d = duct(&mut p, 0, 0.0, 8000.0);
    let drain = p.add(0, Kind::Pipe { a: p2(0.0, 5000.0), b: p2(10_000.0, 5000.0), dia: 100.0, z: 500.0, sys: PipeSys::Sanitary });
    p.prices.insert("duct:400x300".into(), 0.0);
    let mut app = app_with(p);
    let hm = heat_values(&mut app, HeatmapMode::Cost);
    assert!(!hm.values.contains_key(&d));
    assert_eq!(hm.none[&d], format!("{} (duct:400x300)", t("단가 없음", "No unit price")));
    let hp = heat_values(&mut app, HeatmapMode::PipeVelocity);
    assert_eq!(hp.none[&drain], t("배수관은 평가 안 함", "Drain pipes are not judged"));
}

/// Mutant 103: ducts of a riser with no source (unfed) keep their local numbers for sizing,
/// but no air is delivered: grey, with the state's name.
#[test]
fn f_unfed_ducts_are_grey() {
    let mut p = crate::props2m_tests::stack();
    p.elements.retain(|e| ![3, 15].contains(&e.id));
    let mut app = app_with(p);
    let hm = heat_values(&mut app, HeatmapMode::DuctVelocity);
    let air = app.airflow();
    assert!(!air.ducts.is_empty() && air.ducts.iter().all(|d| d.state == crate::airflow::State::Unfed));
    assert!(air.ducts.iter().any(|d| d.v.is_finite()), "some keep a number");
    assert!(hm.values.is_empty());
    assert!(air.ducts.iter().all(|d| hm.none[&d.id] == t("공급원 없음", "No source")));
}

/// Mutant 107 and later 6: a limit of 0 and a value of 0 is at the limit, not over it; the
/// tray's tooltip says it is the circuit nearest its limit.
#[test]
fn f_zero_limit_and_tray_words() {
    let h = |v, limit| Heat { v, limit, text: String::new() };
    assert_eq!(heat_colour(&h(0.0, Some(0.0)), 0.0), heatmap_color(0.0));
    assert_eq!(heat_colour(&h(0.01, Some(0.0)), 0.0), RED);
    let (p, long, ..) = tray_case();
    let mut app = app_with(p);
    let hm = heat_values(&mut app, HeatmapMode::VoltageDrop);
    assert!(hm.values[&long].text.starts_with(&format!("{}: ", t("한도에 가장 가까운 회로", "The circuit nearest its limit"))), "{}", hm.values[&long].text);
}

/// Later 2: the legend bar of a scale without a limit ends in amber, like the faces, and
/// only a limit's bar turns red past the limit.
#[test]
fn f_legend_bar_has_no_red_without_a_limit() {
    let top = bar_colour(Scale::Max, 0.95, 1.0);
    assert_ne!(top, RED);
    assert_eq!(top, heatmap_color(0.66 * 0.975));
    assert_eq!(bar_colour(Scale::Max, 0.0, 0.1), heatmap_color(0.033));
    assert_eq!(bar_colour(Scale::Limit(5.0), 0.7, 0.8), RED);
    assert_eq!(bar_colour(Scale::Each, 0.7, 0.8), RED);
    assert_eq!(bar_colour(Scale::Limit(5.0), 0.2, 0.3), heatmap_color(0.25));
}

// ---------------------------------------------------------------------------
// v3-fix2 (review 2)
// ---------------------------------------------------------------------------

/// Review 2, mutant 211: 21 values 1..21. The 95 % rank is ceil(21 x 0.95) = ceil(19.95),
/// the 20th, 20; rounding down would give the 19th.
#[test]
fn g_scale_top_of_21() {
    assert_eq!(scale_top((1..=21).map(f64::from).collect()), (20.0, true));
    assert_eq!(scale_top((1..=21).rev().map(f64::from).collect()), (20.0, true));
}

/// Review 2, later 2: a map that is mostly 0. Twenty 0 and one 1,000,000: the 95 % rank
/// (the 20th) is 0, but one is more, so the top is the largest, 1,000,000, with no
/// "or more"; the big one is amber (0.66) and the zeros blue (0). All 0: the top is 0.
#[test]
fn g_mostly_zero_map_tops_at_the_largest() {
    let mut v = vec![0.0; 20];
    v.push(1e6);
    assert_eq!(scale_top(v), (1e6, false));
    assert_eq!(scale_top(vec![0.0; 25]), (0.0, false));
    // 19 of 0 and two of 5: the 20th is 5, as before
    let mut v = vec![0.0; 19];
    v.extend([5.0, 5.0]);
    assert_eq!(scale_top(v), (5.0, true));
    let mut hm = HeatMap { mode: HeatmapMode::Cost, ..Default::default() };
    for id in 1..=20 {
        hm.values.insert(id, Heat { v: 0.0, limit: None, text: String::new() });
    }
    hm.values.insert(21, Heat { v: 1e6, limit: None, text: String::new() });
    let face = |id: u64| Face { pts: vec![], n: crate::view3d::v3(0.0, 0.0, 1.0), color: Color32::from_rgb(0, 100, 200), edge: Color32::BLACK, edges: 0, id, alpha: 255, lines: None, solid: 0, cut: false };
    let mut faces: Vec<Face> = (1..=21).map(face).collect();
    let s = hm.paint(&mut faces);
    assert_eq!((s.top, s.capped), (1e6, false));
    assert_eq!((faces[0].color, faces[20].color), (heatmap_color(0.0), heatmap_color(0.66)));
}

/// Review 3, mutant 305: a map whose 95 % rank is below 0. None of today's values is
/// (a cost needs a unit price over 0, areas and lengths are at least 0, the carbon factors
/// are all over 0), but the rule must not break if one is. Twenty of -5 and one of 10: the
/// 20th is -5, not over 0, so the top is the largest, 10, with no "or more"; the legend
/// reads 0, 5.00, 10.00. All below 0: the top is the largest, -1, and the legend has only
/// its 0 (the same as a map of all 0).
#[test]
fn g_negative_rank_tops_at_the_largest() {
    let mut v = vec![-5.0; 20];
    v.push(10.0);
    assert_eq!(scale_top(v), (10.0, false));
    let mut v = vec![-5.0; 24];
    v.push(-1.0);
    assert_eq!(scale_top(v), (-1.0, false));
    let mut hm = HeatMap { mode: HeatmapMode::EmbodiedCarbon, ..Default::default() };
    for id in 1..=20 {
        hm.values.insert(id, Heat { v: -5.0, limit: None, text: String::new() });
    }
    hm.values.insert(21, Heat { v: 10.0, limit: None, text: String::new() });
    let face = |id: u64| Face { pts: vec![], n: crate::view3d::v3(0.0, 0.0, 1.0), color: Color32::from_rgb(0, 100, 200), edge: Color32::BLACK, edges: 0, id, alpha: 255, lines: None, solid: 0, cut: false };
    let mut faces: Vec<Face> = (1..=21).map(face).collect();
    let s = hm.paint(&mut faces);
    assert_eq!((s.top, s.capped), (10.0, false));
    let (_, _, ticks) = legend_text(&hm, s, false);
    assert_eq!(ticks, [(0.0, "0".to_string()), (0.5, "5.00".to_string()), (1.0, "10.00".to_string())]);
    for id in 1..=21 {
        hm.values.insert(id, Heat { v: if id == 21 { -1.0 } else { -5.0 }, limit: None, text: String::new() });
    }
    let s = hm.paint(&mut faces);
    assert_eq!((s.top, s.capped), (-1.0, false));
    let (_, _, ticks) = legend_text(&hm, s, false);
    assert_eq!(ticks, [(0.0, "0".to_string())]);
}

/// Review 2, mutant 216: an infinite limit is no value: grey, counted with no value, and the
/// tooltip says so.
#[test]
fn g_infinite_limit_is_no_value() {
    let mut hm = HeatMap { mode: HeatmapMode::DuctVelocity, scale: Scale::Each, ..Default::default() };
    hm.values.insert(1, Heat { v: 3.0, limit: Some(f64::INFINITY), text: "3 m/s".into() });
    hm.values.insert(2, Heat { v: 3.0, limit: Some(6.0), text: "3 m/s".into() });
    let face = |id: u64| Face { pts: vec![], n: crate::view3d::v3(0.0, 0.0, 1.0), color: Color32::from_rgb(0, 100, 200), edge: Color32::BLACK, edges: 0, id, alpha: 255, lines: None, solid: 0, cut: false };
    let mut faces = vec![face(1), face(2)];
    let s = hm.paint(&mut faces);
    assert_eq!((s.none, s.judged), (1, 2));
    assert_eq!(faces[0].color, GREY);
    assert_eq!(hm.tip(1).unwrap(), t("값 없음: 숫자가 아님", "No value: not a number"));
    assert_eq!(hm.tip(2).unwrap(), "3 m/s");
}
