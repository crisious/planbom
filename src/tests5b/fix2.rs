//! 5B-2 fix 2: details group storeys only when all they draw is the same (tags in a
//! table), BWO numbers are never left out, far rooms and notes are drawn, oblique faces
//! are ordered where they overlap, long names are cut, plans go by height, the bundle's
//! plan picture, the riser's gaps and trays, the ASCII names, the A1 rule, and the
//! reviewer's mutants 902, 903, 908, 911, 912, 916, 917 and 919. Expected values are
//! worked by hand.
use super::tests5b_v10::{page_streams, tj};
use super::*;
use crate::model::{EquipType, Level, WallType};

fn ascii() -> PdfPlotExtOptions {
    PdfPlotExtOptions { text_mode: PdfTextMode::Base14Ascii, ..Default::default() }
}

fn texts(stream: &str) -> Vec<String> {
    tj(stream).into_iter().map(|t| t.4).collect()
}

/// `n` storeys 1F.. 4,000 mm apart, each with the room MECH 1,000..9,000 x 1,000..7,000,
/// its wall along the top and a unit AHU-1 at (4,000, 4,000) (2,000 x 1,000).
fn storeys(n: usize) -> Project {
    let mut p = Project::blank();
    p.levels = (0..n).map(|i| Level { name: format!("{}F", i + 1), elev: 4000.0 * i as f32, height: 4000.0 }).collect();
    for l in 0..n {
        p.add(l, Kind::Room { a: p2(1000.0, 1000.0), b: p2(9000.0, 7000.0), name: "MECH".into(), num: String::new() });
        p.add(l, Kind::Wall { a: p2(1000.0, 7000.0), b: p2(9000.0, 7000.0), t: 200.0, h: 3600.0, wt: WallType::Int200 });
        p.add(l, Kind::Equip { p: p2(4000.0, 4000.0), w: 2000.0, d: 1000.0, h: 1800.0, rot: 0.0, et: EquipType::Ahu, name: "AHU-1".into() });
    }
    p
}

fn detail_titles(out: &PdfExport) -> Vec<String> {
    out.sheets.iter().filter(|s| matches!(s.kind, SheetKind::MechDetail { .. })).map(|s| s.title.clone()).collect()
}

/// A pipe in the room of DN80 on 1F and 3F and DN100 on 2F: 2F is a sheet of its own,
/// and 1F and 3F, alike but not next to each other, are one sheet written '1F, 3F SAME',
/// never '1F-3F' (reviewer mutant 908).
#[test]
fn fix2_detail_splits_on_a_pipe_size_and_lists_storeys_apart() {
    let mut p = storeys(3);
    for (l, dia) in [(0, 80.0), (1, 100.0), (2, 80.0)] {
        p.add(l, Kind::Pipe { a: p2(2000.0, 2000.0), b: p2(8000.0, 2000.0), dia, z: 2600.0, sys: PipeSys::HwSupply });
    }
    let t = detail_titles(&export_pdf(&p, &ascii()));
    assert_eq!(t.len(), 2, "{t:?}");
    assert!(t[0].ends_with("MECH 1F, 3F SAME"), "{t:?}");
    assert!(t[1].ends_with("MECH 2F"), "{t:?}");
    assert!(!t.iter().any(|x| x.contains("1F-3F")), "{t:?}");
    // the same pipe on all three: one sheet, a run
    let mut q = storeys(3);
    for l in 0..3 {
        q.add(l, Kind::Pipe { a: p2(2000.0, 2000.0), b: p2(8000.0, 2000.0), dia: 80.0, z: 2600.0, sys: PipeSys::HwSupply });
    }
    assert_eq!(detail_titles(&export_pdf(&q, &ascii())), vec!["MECH DETAIL: MECH 1F-3F SAME".to_string()]);
}

/// A diffuser of 300 CMH on 1F and 2F and 400 CMH on 3F: the flow is drawn, so 3F is a
/// sheet of its own; the same place at 1,000 mm more above its floor splits as well.
#[test]
fn fix2_detail_splits_on_flow_and_height() {
    let mut p = storeys(3);
    for (l, flow) in [(0, 300.0), (1, 300.0), (2, 400.0)] {
        p.add(l, Kind::Terminal { p: p2(7000.0, 5000.0), size: 300.0, flow, z: 2700.0, sys: DuctSys::Supply });
    }
    assert_eq!(detail_titles(&export_pdf(&p, &ascii())), vec!["MECH DETAIL: MECH 1F-2F SAME".to_string(), "MECH DETAIL: MECH 3F".to_string()]);
    let mut q = storeys(2);
    for (l, z) in [(0, 2700.0), (1, 3700.0)] {
        q.add(l, Kind::Terminal { p: p2(7000.0, 5000.0), size: 300.0, flow: 300.0, z, sys: DuctSys::Supply });
    }
    assert_eq!(detail_titles(&export_pdf(&q, &ascii())).len(), 2);
}

/// Three storeys alike but for the unit's tag (AHU-101, 201, 301): one sheet, with the
/// table 'TAGS BY STOREY' whose rows are the storeys and its column the unit; the plan's
/// BWO numbers are not on it (they differ by storey) but said to be on each plan.
#[test]
fn fix2_detail_tags_differ_one_sheet_and_a_table() {
    let mut p = storeys(3);
    for e in p.elements.iter_mut() {
        if let Kind::Equip { name, .. } = &mut e.kind {
            *name = format!("AHU-{}01", e.level + 1);
        }
    }
    for l in 0..3 {
        p.add(l, Kind::Text { p: p2(6000.0, 2000.0), s: "BWO-D 300x300".into(), size: 2.5 });
    }
    let out = export_pdf(&p, &ascii());
    let t = detail_titles(&out);
    assert_eq!(t, vec!["MECH DETAIL: MECH 1F-3F SAME".to_string()]);
    let i = out.sheets.iter().position(|s| matches!(s.kind, SheetKind::MechDetail { .. })).unwrap();
    let st = &page_streams(&out.bytes)[i];
    let x = texts(st);
    assert!(x.contains(&"TAGS BY STOREY".to_string()) && x.contains(&"STOREY".to_string()) && x.contains(&"AHU".to_string()), "{x:?}");
    for (storey, tag) in [("1F", "AHU-101"), ("2F", "AHU-201"), ("3F", "AHU-301")] {
        let row = tj(st).into_iter().find(|t| t.4 == storey).unwrap_or_else(|| panic!("{storey}: {x:?}"));
        // the tag on the same row as its storey
        assert!(tj(st).iter().any(|t| t.4 == tag && (t.3 - row.3).abs() < 0.01), "{tag}");
    }
    assert!(x.contains(&"BWO NUMBERS DIFFER BY STOREY: SEE EACH PLAN".to_string()), "{x:?}");
    assert!(!x.iter().any(|t| t.starts_with('B') && t[1..].parse::<usize>().is_ok()), "no number on the detail: {x:?}");
    // tags alike: no table
    let out = export_pdf(&storeys(3), &ascii());
    let i = out.sheets.iter().position(|s| matches!(s.kind, SheetKind::MechDetail { .. })).unwrap();
    assert!(!texts(&page_streams(&out.bytes)[i]).contains(&"TAGS BY STOREY".to_string()));
}

/// 90 storeys whose unit tags all differ, in a room as wide as the paper lets the
/// drawing be: the table does not fit beside it, so it goes on sheets after it
/// ('TAGS (k/n)'), and over them each storey's tag is written exactly once.
#[test]
fn fix2_tag_table_goes_on_to_more_sheets() {
    let n = 90;
    let mut p = Project::blank();
    p.levels = (0..n).map(|i| Level { name: format!("{}F", i + 1), elev: 4000.0 * i as f32, height: 4000.0 }).collect();
    for l in 0..n {
        p.add(l, Kind::Room { a: p2(0.0, 0.0), b: p2(40_000.0, 12_000.0), name: "MECH".into(), num: String::new() });
        p.add(l, Kind::Equip { p: p2(4000.0, 4000.0), w: 2000.0, d: 1000.0, h: 1800.0, rot: 0.0, et: EquipType::Ahu, name: format!("AHU-T{:03}", l + 1) });
    }
    let opts = PdfPlotExtOptions { include_sections: false, include_spool_iso: false, include_sld: false, include_riser: false, include_schedule: false, ..ascii() };
    let out = export_pdf(&p, &opts);
    let more: Vec<usize> = out.sheets.iter().enumerate().filter(|(_, s)| matches!(s.kind, SheetKind::MechTags { .. })).map(|(i, _)| i).collect();
    assert!(!more.is_empty(), "{:?}", out.sheets);
    let last = &out.sheets[*more.last().unwrap()];
    assert!(last.title.ends_with(&format!("TAGS ({}/{})", more.len() + 1, more.len() + 1)), "{}", last.title);
    let pages = page_streams(&out.bytes);
    let first = out.sheets.iter().position(|s| matches!(s.kind, SheetKind::MechDetail { .. })).unwrap();
    let mut seen = BTreeMap::new();
    for i in std::iter::once(first).chain(more.iter().copied()) {
        for t in texts(&pages[i]) {
            if t.starts_with("AHU-T") && t.len() == 8 {
                *seen.entry(t).or_insert(0) += 1;
            }
        }
    }
    // the detail draws its first storey's unit as 'AHU-T001 2000x1000 mm', not a row
    assert_eq!(seen.len(), n, "{seen:?}");
    assert!(seen.values().all(|c| *c == 1), "{seen:?}");
}

/// 120 BWO marks at one point of a small plan: the first few go next to the mark, more
/// on rings farther off tied to it by a 0.3 pt leader line, the rest on the schedule
/// with storey and place. Every number is on the plan or listed, exactly once.
#[test]
fn fix2_no_bwo_number_is_left_out() {
    let mut p = storeys(1);
    for _ in 0..120 {
        p.add(0, Kind::Text { p: p2(5000.0, 5500.0), s: "BWO-D 300x300".into(), size: 2.5 });
    }
    let out = export_pdf(&p, &ascii());
    let pages = page_streams(&out.bytes);
    let plan = texts(&pages[0]);
    let mut count = vec![0usize; 121];
    for t in &plan {
        if let Some(n) = t.strip_prefix('B').and_then(|n| n.parse::<usize>().ok()) {
            count[n] += 1;
        }
    }
    let on_plan = count.iter().filter(|c| **c > 0).count();
    let mut listed = 0;
    for (i, sh) in out.sheets.iter().enumerate() {
        if let SheetKind::Schedule { .. } = sh.kind {
            let x = texts(&pages[i]);
            for (k, t) in x.iter().enumerate() {
                if let Some(n) = t.strip_prefix("BWO B").and_then(|n| n.parse::<usize>().ok()) {
                    if x.get(k + 1).is_some_and(|s| s == "NOT ON PLAN (1F, X 5000, Y 5500)") {
                        count[n] += 1;
                        listed += 1;
                    }
                }
            }
        }
    }
    assert!(on_plan > 6 && listed > 0, "near, far and listed: {on_plan} on the plan, {listed} listed");
    assert!(count[1..].iter().all(|c| *c == 1), "{count:?}");
    // a leader: its width, then a line from the mark's circle (1.6 pt off the mark)
    let lines: Vec<&str> = pages[0].lines().collect();
    let leaders = lines.windows(3).filter(|w| w[1] == "0.30 w" && w[2].ends_with(" l S")).count();
    // near places take a handful; the rings at most 8 x 4 = 32 more (17 here: the rest
    // of the ring places fall on other labels)
    assert!((10..=32).contains(&leaders), "{leaders} leaders");
    assert!(plan.contains(&format!("{listed} BWO NUMBERS WITH NO PLACE: SEE THE SCHEDULE")), "{plan:?}");
    // the plan drawn for the list puts down what the real plan does
    let plan_s = sheet_plan(&p, &ascii());
    let (pw, ph) = plan_s.cfg.paper.size_pt();
    let lost = lost_bwo(&p, &plan_s.cfg, &plan_s.bwo, &plan_s.plan_view, Some(plan_s.sec_at), &[0], pw, ph, PdfTextMode::Base14Ascii);
    assert_eq!(lost.len(), listed);
    assert!(lost.iter().all(|l| l.0 == 0 && l.2 == 5000.0 && l.3 == 5500.0));
}

/// A model of only rooms and notes 1,000 km from the origin: the plan is of them (their
/// names drawn inside the clip), with nothing told as left out. A note far from a
/// building is counted in the result notes.
#[test]
fn fix2_rooms_and_notes_far_away_are_drawn() {
    let mut p = Project::blank();
    p.levels.truncate(1);
    p.add(0, Kind::Room { a: p2(1.0e6, 1.0e6), b: p2(1.0e6 + 8000.0, 1.0e6 + 6000.0), name: "FAR ROOM".into(), num: String::new() });
    p.add(0, Kind::Text { p: p2(1.0e6 + 1000.0, 1.0e6 + 1000.0), s: "FAR NOTE".into(), size: 2.5 });
    let plan = sheet_plan(&p, &ascii());
    let c = plan.plan_view.clip;
    let q = plan.plan_view.pt(p2(1.0e6 + 4000.0, 1.0e6 + 3000.0));
    assert!(q.0 > c[0] && q.0 < c[2] && q.1 > c[1] && q.1 < c[3], "{q:?} in {c:?}");
    let out = export_pdf(&p, &ascii());
    let x = texts(&page_streams(&out.bytes)[0]);
    assert!(x.contains(&"FAR NOTE".to_string()), "{x:?}");
    assert!(!out.notes.iter().any(|n| n.contains("그림 범위 밖")), "{:?}", out.notes);
    // a building at the origin and one note 1,000 km away: the note is told
    let mut b = storeys(1);
    b.add(0, Kind::Text { p: p2(1.0e6, 0.0), s: "FAR".into(), size: 2.5 });
    let out = export_pdf(&b, &ascii());
    assert!(out.notes.iter().any(|n| n == "평면도의 그림 범위 밖에 있어 보이지 않는 요소 1개 (실, 글, 격자, 치수)"), "{:?}", out.notes);
}

/// Pipes alone, 100 m from the origin, bound the plan (reviewer mutant 903).
#[test]
fn fix2_pipes_alone_bound_the_plan() {
    let mut p = Project::blank();
    p.levels.truncate(1);
    p.add(0, Kind::Pipe { a: p2(100_000.0, 50_000.0), b: p2(120_000.0, 50_000.0), dia: 100.0, z: 2600.0, sys: PipeSys::HwSupply });
    let v = sheet_plan(&p, &ascii()).plan_view;
    for x in [100_000.0, 120_000.0] {
        let q = v.pt(p2(x, 50_000.0));
        assert!(q.0 >= v.clip[0] && q.0 <= v.clip[2] && q.1 >= v.clip[1] && q.1 <= v.clip[3], "{q:?} {:?}", v.clip);
    }
}

/// A3 while the plans fit it at 1:200, whatever scale is asked: 60 m fits (1:200 exactly,
/// reviewer mutant 902), also asked at 1:50; 100 m does not, so A1 and the note (919).
#[test]
fn fix2_a1_only_when_a3_does_not_hold_1_200() {
    let wide = |w: f32| {
        let mut p = Project::blank();
        p.levels.truncate(1);
        p.add(0, Kind::Wall { a: p2(0.0, 0.0), b: p2(w, 0.0), t: 200.0, h: 3600.0, wt: WallType::Ext300 });
        p.add(0, Kind::Wall { a: p2(0.0, 0.0), b: p2(0.0, 20_000.0), t: 200.0, h: 3600.0, wt: WallType::Ext300 });
        p
    };
    let p = wide(60_000.0);
    let a3 = sheet_plan(&p, &ascii());
    assert_eq!(a3.cfg.paper, PaperSize::A3Landscape);
    assert_eq!(a3.plan_view.denom, 200);
    let at50 = sheet_plan(&p, &PdfPlotExtOptions { scale_denom: 50, ..ascii() });
    assert_eq!(at50.cfg.paper, PaperSize::A3Landscape);
    assert!(!at50.notes.iter().any(|n| n.contains("A1")), "{:?}", at50.notes);
    let big = sheet_plan(&wide(100_000.0), &ascii());
    assert_eq!(big.cfg.paper, PaperSize::A1Landscape);
    assert!(big.notes.iter().any(|n| n.starts_with("평면도가 A3에서 1:") && n.ends_with("A1으로 그렸습니다")), "{:?}", big.notes);
    // a paper the user chose stays, without the note
    let chosen = sheet_plan(&wide(100_000.0), &PdfPlotExtOptions { paper: Some(PaperSize::A3Landscape), ..ascii() });
    assert_eq!(chosen.cfg.paper, PaperSize::A3Landscape);
    assert!(!chosen.notes.iter().any(|n| n.contains("A1")));
}

/// Riser columns a sheet holds (64 pt each between the storey names and the counts):
/// 13 on A3 and 31 on A1, as the reviewer counted (reviewer mutant 911).
#[test]
fn fix2_riser_columns_a_sheet() {
    assert_eq!(riser_room(PaperSize::A3Landscape.size_pt().0), 13);
    assert_eq!(riser_room(PaperSize::A1Landscape.size_pt().0), 31);
}

/// BWO marks are on the BWO rows only, not counted as notes (reviewer mutant 912).
#[test]
fn fix2_bwo_not_in_the_text_row() {
    let mut p = storeys(1);
    for _ in 0..3 {
        p.add(0, Kind::Text { p: p2(5000.0, 5500.0), s: "BWO-D 300x300".into(), size: 2.5 });
    }
    p.add(0, Kind::Text { p: p2(2000.0, 2000.0), s: "NOTE".into(), size: 2.5 });
    let rows = schedule_rows(&p, &bwo_numbers(&p));
    let text: Vec<&[String; 4]> = rows.iter().filter(|r| r[0] == "TEXT").collect();
    assert_eq!(text.len(), 1);
    assert_eq!(text[0][2], "1");
    assert!(rows.iter().any(|r| r[0] == "BWO B1-B3" && r[2] == "3"), "{rows:?}");
    // the same opening on 1F and 3F only: '1F, 3F', never the run '1F-3F'
    let mut q = storeys(3);
    for l in [0, 2] {
        q.add(l, Kind::Text { p: p2(5000.0, 5500.0), s: "BWO-D 300x300".into(), size: 2.5 });
    }
    let rows = schedule_rows(&q, &bwo_numbers(&q));
    assert!(rows.iter().any(|r| r[0] == "BWO B1-B2" && r[1] == "BWO-D 300x300 (1F, 3F)"), "{rows:?}");
    q.add(1, Kind::Text { p: p2(5000.0, 5500.0), s: "BWO-D 300x300".into(), size: 2.5 });
    let rows = schedule_rows(&q, &bwo_numbers(&q));
    assert!(rows.iter().any(|r| r[1] == "BWO-D 300x300 (1F-3F, 3 LEVELS)"), "{rows:?}");
}

/// A label whose places are all outside the drawing area is left out, counted
/// (reviewer mutant 916); one inside goes down.
#[test]
fn fix2_label_outside_the_area_is_not_placed() {
    let mut placer = LabelPlacer::new([100.0, 100.0, 300.0, 300.0]);
    let mut s = PdfStream::new();
    let l = |x: f64, y: f64| Label { text: "X".into(), font: "F1", size: 6.0, rgb: (0.0, 0.0, 0.0), cands: vec![(x, y)] };
    assert!(!placer.put(&mut s, &l(20.0, 20.0), PdfTextMode::Base14Ascii));
    assert!(!placer.put(&mut s, &l(298.0, 200.0), PdfTextMode::Base14Ascii), "half out");
    assert!(placer.put(&mut s, &l(200.0, 200.0), PdfTextMode::Base14Ascii));
    assert_eq!((placer.placed, placer.skipped), (1, 2));
}

/// Two ducts end to end, 400 x 300 and 600 x 300: two labels, one each (reviewer
/// mutant 917); two of one size end to end: one.
#[test]
fn fix2_ducts_of_two_sizes_two_labels() {
    let count = |w2: f32| {
        let mut p = storeys(1);
        p.elements.retain(|e| !matches!(e.kind, Kind::Equip { .. }));
        p.add(0, Kind::Duct { a: p2(12_000.0, 12_000.0), b: p2(20_000.0, 12_000.0), w: 400.0, h: 300.0, z: 2800.0, sys: DuctSys::Supply });
        p.add(0, Kind::Duct { a: p2(20_000.0, 12_000.0), b: p2(28_000.0, 12_000.0), w: w2, h: 300.0, z: 2800.0, sys: DuctSys::Supply });
        let x = texts(&page_streams(&export_pdf(&p, &ascii()).bytes)[0]);
        x.iter().filter(|t| t.starts_with("SA 400x300") || t.starts_with("SA 600x300")).count()
    };
    assert_eq!(count(600.0), 2);
    assert_eq!(count(400.0), 1);
}

/// A project name far longer than the title block: cut with '...' within its box, in
/// the title block (ASCII) and in the banner (Hangul).
#[test]
fn fix2_long_names_are_cut() {
    let (t, size) = fit_text(&"LONG PROJECT NAME ".repeat(20), 9.0, 200.0, PdfTextMode::Base14Ascii);
    assert!(t.ends_with("...") && size == 5.0, "{t}");
    assert!(text_w(&t, size, "F1", PdfTextMode::Base14Ascii) <= 200.0);
    assert_eq!(fit_text("SHORT", 9.0, 200.0, PdfTextMode::Base14Ascii), ("SHORT".to_string(), 9.0));
    let name = "PROJECT ".repeat(40);
    let out = export_pdf(&storeys(1), &PdfPlotExtOptions { project_name: name.clone(), ..ascii() });
    let (pw, _) = PaperSize::A3Landscape.size_pt();
    for st in page_streams(&out.bytes) {
        for t in tj(&st) {
            if t.4.starts_with("PROJECT PROJECT") {
                assert!(t.4.ends_with("..."), "{}", t.4);
                assert!(t.2 + text_w(&t.4, t.1, &t.0, PdfTextMode::Base14Ascii) <= pw - 28.0, "{} at {}", t.4, t.2);
            }
        }
    }
    // Hangul: the banner's glyphs stay on the paper
    let hangul = export_pdf(&storeys(1), &PdfPlotExtOptions { project_name: "아주 긴 프로젝트 이름 ".repeat(30), ..Default::default() });
    let st = &page_streams(&hangul.bytes)[0];
    let xs: Vec<f64> = st.lines().filter(|l| l.ends_with(" l") || l.ends_with(" m")).filter_map(|l| l.split_whitespace().next()?.parse().ok()).collect();
    assert!(xs.iter().all(|x| *x <= pw), "{:?}", xs.iter().cloned().fold(0.0, f64::max));
}

/// Plans go by floor height: storeys made 2F, 1F, B1 are drawn B1, 1F, 2F.
#[test]
fn fix2_plans_go_by_height() {
    let mut p = Project::blank();
    p.levels = vec![
        Level { name: "2F".into(), elev: 4000.0, height: 4000.0 },
        Level { name: "1F".into(), elev: 0.0, height: 4000.0 },
        Level { name: "B1".into(), elev: -3900.0, height: 3900.0 },
    ];
    let t: Vec<String> = sheet_plan(&p, &ascii()).sheets.iter().filter(|s| matches!(s.kind, SheetKind::Plan { .. })).map(|s| s.title.clone()).collect();
    assert_eq!(t, vec!["PLAN: B1", "PLAN: 1F", "PLAN: 2F"]);
}

/// The bundle's plan picture is of the lowest storey at or above the ground, its name
/// written in it: B1 and 1F give 1F; B2 and B1 alone give B2.
#[test]
fn fix2_bundle_plan_picture_storey_and_name() {
    let mut p = Project::blank();
    p.levels = vec![
        Level { name: "2F".into(), elev: 4000.0, height: 4000.0 },
        Level { name: "B1".into(), elev: -3900.0, height: 3900.0 },
        Level { name: "1F".into(), elev: 0.0, height: 4000.0 },
    ];
    assert_eq!(crate::autobim::bundle_plan_level(&p), 2);
    assert_eq!(plan_png_label(&p, 2), "PLAN 1F FL+0");
    p.levels = vec![Level { name: "B1".into(), elev: -3900.0, height: 3900.0 }, Level { name: "B2".into(), elev: -7800.0, height: 3900.0 }];
    assert_eq!(crate::autobim::bundle_plan_level(&p), 1);
    assert_eq!(plan_png_label(&p, 1), "PLAN B2 FL-7800");
    let plain = crate::autobim::render_plan_png(&p, 1, 320, 200);
    let named = crate::autobim::render_plan_png_named(&p, 1, 320, 200, Some("PLAN B2 FL-7800"));
    assert_ne!(plain, named, "the name is drawn");
}

/// The riser sheet counts trays on each storey: two on 1F, none on 2F.
#[test]
fn fix2_riser_counts_trays() {
    let mut p = Project::blank();
    for _ in 0..2 {
        p.add(0, Kind::Tray { a: p2(1000.0, 1000.0), b: p2(9000.0, 1000.0), w: 300.0, h: 100.0, z: 3000.0, sys: Default::default() });
    }
    crate::mepeng::create_riser_stubs(&mut p, &crate::mepeng::RiserSpec {
        kind: crate::mepeng::RiserKind::Pipe(PipeSys::Fire),
        x: 500.0,
        y: 500.0,
        z_by_level: vec![2800.0, 2800.0],
        size_by_level: vec![(100.0, 100.0), (100.0, 100.0)],
        dir: p2(1.0, 0.0),
        levels: vec![0, 1],
        tag: vec![],
    });
    let out = export_pdf(&p, &ascii());
    let i = out.sheets.iter().position(|s| matches!(s.kind, SheetKind::Riser { .. })).unwrap();
    let x = texts(&page_streams(&out.bytes)[i]);
    assert!(x.iter().any(|t| t.contains("TRAY:2 ")), "{x:?}");
    assert!(x.iter().any(|t| t.contains("TRAY:0 ")), "{x:?}");
}

/// What ASCII keeps of a name: its ASCII part, words apart only where letters stood
/// between letters or digits; nothing of letters or digits left: the fallback.
#[test]
fn fix2_ascii_part_keeps_what_ascii_can_write() {
    for (s, want) in [
        ("지하1층", "1"),
        ("AHU-지하", "AHU-"),
        ("기계실 B01", "B01"),
        ("A동 B동", "A B"),
        ("설비(1)", "(1)"),
        ("A동B", "A B"),
        ("분전반-가", "PNL"),
        ("점검구", "PNL"),
        ("AHU-1", "AHU-1"),
    ] {
        assert_eq!(ascii_part(s, "PNL"), want, "{s}");
    }
}

/// With `max_spool_sheets` 0 the spools are still counted: '스풀 n개 중 0개'. With no
/// equipment or panel and details asked for, the note says why there is none.
#[test]
fn fix2_notes_for_no_spools_and_no_detail() {
    let mut p = Project::blank();
    p.levels.truncate(1);
    p.add(0, Kind::Pipe { a: p2(0.0, 0.0), b: p2(6000.0, 0.0), dia: 100.0, z: 2600.0, sys: PipeSys::HwSupply });
    p.add(0, Kind::Pipe { a: p2(6000.0, 0.0), b: p2(6000.0, 6000.0), dia: 100.0, z: 2600.0, sys: PipeSys::HwSupply });
    let plan = sheet_plan(&p, &PdfPlotExtOptions { max_spool_sheets: 0, ..ascii() });
    assert!(plan.spool_total > 0, "the model has spools");
    let want = format!("스풀 {}개 중 0개를 그렸습니다 (max_spool_sheets 0)", plan.spool_total);
    assert!(plan.notes.contains(&want), "{:?}", plan.notes);
    assert!(plan.notes.contains(&"장비나 분전반이 없어 기계실 상세도를 만들지 않았습니다".to_string()), "{:?}", plan.notes);
    let off = sheet_plan(&p, &PdfPlotExtOptions { include_mech_detail: false, ..ascii() });
    assert!(!off.notes.iter().any(|n| n.contains("상세도")));
}

/// A-A at y = 1,000 looks to +y. A wall along x at y = 4,000 (200 thick, x 0..10,000)
/// and a duct running obliquely from (0, 1,500) to (10,000, 6,500): near x = 1,000 the
/// duct (depth about 1,000) is before the wall (2,900), near x = 9,000 (about 5,000)
/// behind it. The last face drawn over (1,000, 2,800) is the duct's, over (9,000, 2,800)
/// the wall's: each where they overlap, not by their mean depth (about 3,000 both).
#[test]
fn fix2_section_orders_oblique_faces_where_they_overlap() {
    let mut p = Project::blank();
    p.levels.truncate(1);
    let wall = p.add(0, Kind::Wall { a: p2(0.0, 4000.0), b: p2(10_000.0, 4000.0), t: 200.0, h: 3600.0, wt: WallType::Int200 });
    let duct = p.add(0, Kind::Duct { a: p2(0.0, 1500.0), b: p2(10_000.0, 6500.0), w: 400.0, h: 300.0, z: 2800.0, sys: DuctSys::Supply });
    let (faces, _) = section_faces(&p, SectionAxis::LongitudinalX, 1000.0);
    let top = |u: f64, z: f64| {
        faces
            .iter()
            .rev()
            .find(|f| {
                let q: Vec<(f64, f64)> = f.pts.iter().map(|p| (f64::from(p.x), f64::from(p.z))).collect();
                let mut inside = false;
                for i in 0..q.len() {
                    let (a, b) = (q[i], q[(i + 1) % q.len()]);
                    if (a.1 > z) != (b.1 > z) && u < a.0 + (z - a.1) / (b.1 - a.1) * (b.0 - a.0) {
                        inside = !inside;
                    }
                }
                inside
            })
            .map(|f| f.id)
    };
    assert_eq!(top(1000.0, 2800.0), Some(duct));
    assert_eq!(top(9000.0, 2800.0), Some(wall));
    // the duct's faces are strips (its depth runs over 5,000 mm: 50 of 100 mm), each
    // with its part of the outline and no seam: the only lines across z are the duct's
    // ends (within 300 mm of x = 0 or 10,000), none at a strip's edge between
    let strips: Vec<&crate::view3d::Face> = faces.iter().filter(|f| f.id == duct && f.lines.is_some()).collect();
    assert!(strips.len() >= 50, "{}", strips.len());
    for f in &strips {
        for l in f.lines.as_ref().unwrap() {
            let across = (l[0].x - l[1].x).abs() < 0.01 && (l[0].z - l[1].z).abs() > 1.0;
            assert!(!across || l[0].x < 300.0 || l[0].x > 9700.0, "a seam drawn at x {}", l[0].x);
        }
        // and only its own part: a strip drawn last must not stroke the far part's edges
        // over the wall
        let (lo, hi) = f.pts.iter().fold((f32::MAX, f32::MIN), |a, p| (a.0.min(p.x), a.1.max(p.x)));
        assert!(f.lines.as_ref().unwrap().iter().flatten().all(|p| p.x >= lo - 0.01 && p.x <= hi + 0.01), "outline beyond its strip");
    }
}
