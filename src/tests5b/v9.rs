//! 5B-2 V9: plans, sections and details at a true scale from one mapping (View2d), nothing
//! drawn off the paper, duct BOP = z - h/2, the overall dimension to the column faces,
//! the north arrow only on plans and details, numbers on dimensions, A3 or A1. Expected
//! values are worked by hand in the comments.
use super::tests5b_v10::{page_streams, tj};
use super::*;
use crate::model::{EquipType, Level, WallType};

fn ascii() -> PdfPlotExtOptions {
    PdfPlotExtOptions { text_mode: PdfTextMode::Base14Ascii, ..Default::default() }
}

fn texts(stream: &str) -> Vec<String> {
    tj(stream).into_iter().map(|t| t.4).collect()
}

/// A building whose columns (500 x 500) stand at the four corners so that their outer
/// faces are 0..`w` and 0..`d`, with a wall between the first two column centres.
fn building(w: f32, d: f32) -> Project {
    let mut p = Project::blank();
    p.levels.truncate(1);
    p.levels[0].name = "1F".into();
    for (x, y) in [(250.0, 250.0), (w - 250.0, 250.0), (w - 250.0, d - 250.0), (250.0, d - 250.0)] {
        p.add(0, Kind::Column { p: p2(x, y), w: 500.0, d: 500.0, h: 3600.0 });
    }
    p.add(0, Kind::Wall { a: p2(250.0, 250.0), b: p2(w - 250.0, 250.0), t: 200.0, h: 3600.0, wt: WallType::Ext300 });
    p
}

/// 5B-2 fix: the building's columns and walls of 1F on every storey, so storeys alike in
/// everything a detail draws are alike (a detail groups storeys only then).
fn same_structure(p: &mut Project) {
    let keep: Vec<Kind> = p.elements.iter().filter(|e| e.level == 0 && matches!(e.kind, Kind::Column { .. } | Kind::Wall { .. })).map(|e| e.kind.clone()).collect();
    for l in 1..p.levels.len() {
        for k in &keep {
            p.add(l, k.clone());
        }
    }
}

/// Every (x, y) a path, rectangle or text of a stream puts down, with whether a clip
/// (`re W n`) was in force: the points drawn outside every clip must be on the paper.
fn points(stream: &str) -> Vec<(f64, f64, bool)> {
    let mut out = Vec::new();
    let mut depth_clip: Vec<bool> = Vec::new();
    let mut clip = false;
    for l in stream.lines() {
        let w: Vec<&str> = l.split_whitespace().collect();
        if l == "q" {
            depth_clip.push(clip);
            continue;
        }
        if l == "Q" {
            clip = depth_clip.pop().unwrap_or(false);
            continue;
        }
        if l.ends_with("re W n") {
            clip = true;
            continue;
        }
        if l.starts_with("BT /") {
            let i = w.iter().position(|t| *t == "Td").unwrap();
            out.push((w[i - 2].parse().unwrap(), w[i - 1].parse().unwrap(), clip));
            continue;
        }
        let nums: Vec<f64> = w.iter().filter_map(|t| t.parse::<f64>().ok()).collect();
        if l.ends_with(" re S") || l.ends_with(" re f") || l.ends_with(" re B") {
            out.push((nums[0], nums[1], clip));
            out.push((nums[0] + nums[2], nums[1] + nums[3], clip));
        } else if w.iter().any(|t| *t == "m" || *t == "l" || *t == "c") {
            for c in nums.chunks(2) {
                if c.len() == 2 {
                    out.push((c[0], c[1], clip));
                }
            }
        }
    }
    out
}

fn off_paper(stream: &str, pw: f64, ph: f64) -> usize {
    points(stream).iter().filter(|(x, y, clip)| !clip && (*x < -0.01 || *y < -0.01 || *x > pw + 0.01 || *y > ph + 0.01)).count()
}

/// Lengths of the straight pieces of the `m .. l .. S` paths of a stream.
fn piece_lengths(stream: &str) -> Vec<f64> {
    let mut out = Vec::new();
    for l in stream.lines().filter(|l| l.ends_with(" S") && l.contains(" m ")) {
        let nums: Vec<f64> = l.split_whitespace().filter_map(|t| t.parse::<f64>().ok()).collect();
        let pts: Vec<(f64, f64)> = nums.chunks(2).filter(|c| c.len() == 2).map(|c| (c[0], c[1])).collect();
        for w in pts.windows(2) {
            out.push((w[1].0 - w[0].0).hypot(w[1].1 - w[0].1));
        }
        if l.ends_with(" h S") && pts.len() > 2 {
            out.push((pts[0].0 - pts[pts.len() - 1].0).hypot(pts[0].1 - pts[pts.len() - 1].1));
        }
    }
    out
}

fn has_len(stream: &str, want: f64) -> bool {
    piece_lengths(stream).iter().any(|l| (l - want).abs() < 0.02)
}

/// V9 test 20: column faces 24,500 x 16,500 mm on A3 at the asked 1:100. By hand the
/// drawing room is 388.4 x 225.0 mm (the viewport less the banner strip), 245 + 16 = 261
/// and 165 + 16 = 181 fit, so 1:100. The 24,000 mm wall is 240 mm x 72 / 25.4 = 680.31
/// pt, the overall dimension 24500 mm is 694.49 pt, the bar is 50 mm = 141.73 pt and
/// reads 50 x 100 = 5,000 mm = '5 m'. A note far outside the building is not in the
/// bounds and is clipped: nothing is drawn off the paper.
#[test]
fn v9_plan_true_scale_24m() {
    let mut p = building(24_500.0, 16_500.0);
    p.add(0, Kind::Text { p: p2(300_000.0, -90_000.0), s: "FAR NOTE".into(), size: 2.5 });
    let out = export_pdf(&p, &ascii());
    assert!(!out.notes.iter().any(|n| n.contains("1:") || n.contains("A1")), "1:100 fits on A3: {:?}", out.notes);
    let pages = page_streams(&out.bytes);
    let plan = &pages[0];
    let t = texts(plan);
    assert!(t.contains(&"SCALE: 1:100".to_string()), "{t:?}");
    assert!(t.contains(&"PAPER: A3  UNITS: mm".to_string()));
    assert!(has_len(plan, 680.31), "the wall at 1:100");
    assert!(t.contains(&"24500 mm".to_string()), "{t:?}");
    assert!(has_len(plan, 694.49), "the overall dimension line");
    assert!(t.contains(&"5 m".to_string()) && has_len(plan, 141.73), "{t:?}");
    let (pw, ph) = PaperSize::A3Landscape.size_pt();
    for (i, s) in pages.iter().enumerate() {
        assert_eq!(off_paper(s, pw, ph), 0, "sheet {}", i + 1);
    }
    assert!(plan.contains(" re W n"), "the plan is clipped");
    // the view is centred: the middle of 0..24500 x 0..16500 is the middle of the A3
    // drawing area [44.85, 143.23, 1145.70, 795.04 - 14 = 781.04] = (595.28, 462.14); (0, 0) is 12,250
    // and 8,250 mm left of and under it, 347.24 and 233.86 pt at 1:100: (248.03, 228.28)
    let (v, used) = view2d([0.0, 0.0, 24_500.0, 16_500.0], drawing_area(pw, ph), 100, &PLAN_SCALES);
    assert!(used && v.denom == 100);
    let (x, y) = v.map(0.0, 0.0);
    assert!((x - 248.03).abs() < 0.01 && (y - 228.28).abs() < 0.01, "{x} {y}");
    // the overall dimension is the walls and columns only: a duct out to 34,000 mm leaves
    // it at 24500 (the plan is still 1:100: 340 + 16 = 356 <= 388.4 mm)
    let mut q = building(24_500.0, 16_500.0);
    q.add(0, Kind::Duct { a: p2(30_000.0, 8000.0), b: p2(34_000.0, 8000.0), w: 400.0, h: 300.0, z: 2800.0, sys: DuctSys::Supply });
    let t = texts(&page_streams(&export_pdf(&q, &ascii()).bytes)[0]);
    let dims: Vec<&String> = t.iter().filter(|s| s.strip_suffix(" mm").is_some_and(|n| n.parse::<f64>().is_ok())).collect();
    assert_eq!(dims, vec!["24500 mm"], "{t:?}");
}

/// V9 test 21: column faces 80,500 x 50,500 mm, asked 1:100. On A3 (chosen): 1:200 is
/// 402.5 + 16 = 418.5 > 388.4, 1:300 is 268.3 + 16 = 284.3 and 168.3 + 16 = 184.3 <= 225.0,
/// so 1:300 and the bar reads 50 x 300 = 15 m. On A1 (chosen): 1:100 is 805 + 16 = 821 >
/// 809.4, 1:200 is 418.5 and 268.5 <= 522.0, so 1:200 and '10 m'. With no paper chosen the
/// plan does not fit A3 at 1:200, so the set goes on A1 and says so.
#[test]
fn v9_plan_true_scale_80m() {
    let p = building(80_500.0, 50_500.0);
    let a3 = export_pdf(&p, &PdfPlotExtOptions { paper: Some(PaperSize::A3Landscape), ..ascii() });
    let t = texts(&page_streams(&a3.bytes)[0]);
    assert!(t.contains(&"SCALE: 1:300".to_string()) && t.contains(&"15 m".to_string()), "{t:?}");
    assert!(a3.notes.iter().any(|n| n.contains("요청 1:100은 A3에 들어가지 않아 1:300")), "{:?}", a3.notes);
    let a1 = export_pdf(&p, &PdfPlotExtOptions { paper: Some(PaperSize::A1Landscape), ..ascii() });
    let t = texts(&page_streams(&a1.bytes)[0]);
    assert!(t.contains(&"SCALE: 1:200".to_string()) && t.contains(&"10 m".to_string()), "{t:?}");
    assert!(a1.notes.iter().any(|n| n.contains("요청 1:100은 A1에 들어가지 않아 1:200")), "{:?}", a1.notes);
    let auto = export_pdf(&p, &ascii());
    let t = texts(&page_streams(&auto.bytes)[0]);
    assert!(t.contains(&"PAPER: A1  UNITS: mm".to_string()) && t.contains(&"SCALE: 1:200".to_string()), "{t:?}");
    assert!(auto.notes.iter().any(|n| n.contains("A1")), "{:?}", auto.notes);
    // the small building stays on A3 when no paper is chosen
    let small = export_pdf(&building(24_500.0, 16_500.0), &ascii());
    assert!(texts(&page_streams(&small.bytes)[0]).contains(&"PAPER: A3  UNITS: mm".to_string()));
}

/// V9 test 22: the bottom of a duct is z - h/2: 400x300 at 2800 is 2800 - 150 = 2650,
/// 1000x400 at 3300 is 3300 - 200 = 3100. B-B cuts at x = 24,500 / 2 = 12,250 and looks to
/// -x: the end of the first duct at x = 12,000 faces it, 400 x 300 mm from 2650 to 2950, at
/// the section's 1:100 that is 4 x 3 mm = 11.34 x 8.50 pt.
#[test]
fn v9_duct_bop_is_the_bottom() {
    let mut p = building(24_500.0, 16_500.0);
    p.add(0, Kind::Duct { a: p2(2000.0, 8000.0), b: p2(12000.0, 8000.0), w: 400.0, h: 300.0, z: 2800.0, sys: DuctSys::Supply });
    p.add(0, Kind::Duct { a: p2(2000.0, 12000.0), b: p2(12000.0, 12000.0), w: 1000.0, h: 400.0, z: 3300.0, sys: DuctSys::Return });
    let out = export_pdf(&p, &ascii());
    let pages = page_streams(&out.bytes);
    let t = texts(&pages[0]);
    assert!(t.iter().any(|x| x.ends_with("400x300 BOP+2650")), "{t:?}");
    assert!(t.iter().any(|x| x.ends_with("1000x400 BOP+3100")), "{t:?}");
    let si = out.sheets.iter().position(|s| matches!(s.kind, SheetKind::Section(SectionAxis::TransverseY))).unwrap();
    let st = texts(&pages[si]);
    assert!(st.iter().any(|x| x == "SA BOP+2650"), "{st:?}");
    assert!(st.contains(&"SCALE: 1:100".to_string()), "{st:?}");
    let box_h = pages[si].lines().filter(|l| l.ends_with(" h B")).any(|l| {
        let n: Vec<f64> = l.split_whitespace().filter_map(|t| t.parse().ok()).collect();
        let (xs, ys): (Vec<f64>, Vec<f64>) = n.chunks(2).map(|c| (c[0], c[1])).unzip();
        let span = |v: &[f64]| v.iter().fold(f64::MIN, |a, b| a.max(*b)) - v.iter().fold(f64::MAX, |a, b| a.min(*b));
        (span(&xs) - 11.34).abs() < 0.02 && (span(&ys) - 8.50).abs() < 0.02
    });
    assert!(box_h, "the 400 x 300 mm duct end at 1:100");
}

/// V9 test 23 (by hand): a ten-storey model drawn larger than its paper would want, with
/// equipment, a note far away and a grid line running out of the building: no sheet
/// draws a point off the paper outside a clip, and the detail sheets' content is all
/// inside `q .. re W n .. Q`.
#[test]
fn v9_nothing_off_the_paper() {
    let mut p = building(60_000.0, 40_000.0);
    for i in 1..10 {
        p.levels.push(Level { name: format!("{}F", i + 1), elev: 4000.0 * i as f32, height: 4000.0 });
    }
    same_structure(&mut p);
    for l in 0..10 {
        p.add(l, Kind::Wall { a: p2(0.0, 0.0), b: p2(60_000.0, 0.0), t: 300.0, h: 4000.0, wt: WallType::Ext300 });
        p.add(l, Kind::Room { a: p2(1000.0, 1000.0), b: p2(9000.0, 7000.0), name: "기계실".into(), num: "B01".into() });
        p.add(l, Kind::Equip { p: p2(4000.0, 4000.0), w: 3000.0, d: 1500.0, h: 2000.0, rot: 0.3, et: EquipType::Ahu, name: format!("AHU-{}", l + 1) });
        p.add(l, Kind::Duct { a: p2(4000.0, 4000.0), b: p2(58_000.0, 4000.0), w: 800.0, h: 400.0, z: 3000.0, sys: DuctSys::Supply });
    }
    p.add(0, Kind::Grid { a: p2(-50_000.0, 0.0), b: p2(150_000.0, 0.0), label: "A".into() });
    p.add(3, Kind::Text { p: p2(-400_000.0, 0.0), s: "FAR".into(), size: 2.5 });
    for paper in [None, Some(PaperSize::A3Landscape)] {
        let out = export_pdf(&p, &PdfPlotExtOptions { paper, ..ascii() });
        let (pw, ph) = media(&out.bytes);
        let pages = page_streams(&out.bytes);
        for (i, s) in pages.iter().enumerate() {
            assert_eq!(off_paper(s, pw, ph), 0, "{paper:?} sheet {} {}", i + 1, out.sheets[i].title);
        }
        let mut details = 0;
        for (i, sh) in out.sheets.iter().enumerate() {
            if let SheetKind::MechDetail { .. } = sh.kind {
                details += 1;
                // the unit and its label come between the clip and its Q
                let s = &pages[i];
                assert!(inside_clip(s).iter().any(|l| l.contains("(AHU-1 3000x1500 mm) Tj")), "{}", sh.title);
            }
        }
        assert_eq!(details, 1, "ten storeys alike are one detail: {:?}", out.sheets);
    }
}

/// The lines between the first `re W n` and the `Q` of its `q`.
fn inside_clip(s: &str) -> Vec<&str> {
    let lines: Vec<&str> = s.lines().collect();
    let at = lines.iter().position(|l| l.ends_with(" re W n")).expect("a clip");
    let mut depth = 1;
    let mut out = Vec::new();
    for l in &lines[at + 1..] {
        match *l {
            "q" => depth += 1,
            "Q" => depth -= 1,
            _ => {}
        }
        if depth == 0 {
            return out;
        }
        out.push(*l);
    }
    panic!("no Q for the clip")
}

/// The page size of the first page.
fn media(pdf: &[u8]) -> (f64, f64) {
    let s = String::from_utf8_lossy(pdf);
    let i = s.find("/MediaBox [0 0 ").unwrap() + "/MediaBox [0 0 ".len();
    let n: Vec<f64> = s[i..i + 40].split(']').next().unwrap().split_whitespace().map(|t| t.parse().unwrap()).collect();
    (n[0], n[1])
}

/// The north arrow (the 'N' over its circle) is on plans and details only, and outside
/// the drawing (below the clip), where no label can be put.
#[test]
fn v9_north_arrow_on_plans_and_details_only() {
    let mut p = building(24_500.0, 16_500.0);
    p.add(0, Kind::Equip { p: p2(5000.0, 5000.0), w: 2000.0, d: 1000.0, h: 1800.0, rot: 0.0, et: EquipType::Ahu, name: "AHU-1".into() });
    crate::mepeng::create_riser_stubs(&mut p, &crate::mepeng::RiserSpec {
        kind: crate::mepeng::RiserKind::Pipe(PipeSys::Fire),
        x: 500.0,
        y: 500.0,
        z_by_level: vec![2800.0],
        size_by_level: vec![(100.0, 100.0)],
        dir: p2(1.0, 0.0),
        levels: vec![0],
        tag: vec![],
    });
    let out = export_pdf(&p, &ascii());
    let pages = page_streams(&out.bytes);
    let (_, vp_b, _, _) = frame_viewport(PaperSize::A3Landscape.size_pt().0, PaperSize::A3Landscape.size_pt().1);
    let mut kinds = Vec::new();
    for (i, sh) in out.sheets.iter().enumerate() {
        let n: Vec<(f64, f64)> = tj(&pages[i]).into_iter().filter(|t| t.4 == "N" && t.1 == 7.5).map(|t| (t.2, t.3)).collect();
        let wants = matches!(sh.kind, SheetKind::Plan { .. } | SheetKind::MechDetail { .. });
        assert_eq!(n.len(), usize::from(wants), "{}", sh.title);
        if let Some((_, y)) = n.first() {
            assert!(*y + 10.0 < vp_b, "below the drawing: {y}");
        }
        kinds.push(wants);
    }
    assert!(kinds.iter().filter(|k| **k).count() >= 2 && kinds.iter().any(|k| !*k), "{:?}", out.sheets);
}

/// A dimension (`Kind::Dim`) says its length: 0..5000 along x reads '5000'.
#[test]
fn v9_dimensions_have_numbers() {
    let mut p = building(24_500.0, 16_500.0);
    p.add(0, Kind::Dim { a: p2(2000.0, 3000.0), b: p2(7000.0, 3000.0), off: 500.0 });
    let t = texts(&page_streams(&export_pdf(&p, &ascii()).bytes)[0]);
    assert!(t.contains(&"5000".to_string()), "{t:?}");
}

/// One detail a room with equipment, on its own level with its walls, at a detail scale;
/// storeys that are the same are one sheet ('1F-3F'). By hand: the room is 8,000 x
/// 6,000 mm; 1:20 is 400 + 16 = 416 > 388.4, 1:50 is 160 + 16 = 176 and 120 + 16 = 136, so 1:50.
/// A fourth storey with the unit moved is a sheet of its own. With no room the area is
/// the units' outline + 1,000 mm. A model without equipment has no detail.
#[test]
fn v9_mech_detail_per_room() {
    let mut p = building(24_500.0, 16_500.0);
    p.levels.push(Level { name: "2F".into(), elev: 4000.0, height: 4000.0 });
    p.levels.push(Level { name: "3F".into(), elev: 8000.0, height: 4000.0 });
    p.levels.push(Level { name: "4F".into(), elev: 12000.0, height: 4000.0 });
    same_structure(&mut p);
    for l in 0..4 {
        p.add(l, Kind::Room { a: p2(1000.0, 1000.0), b: p2(9000.0, 7000.0), name: "MECH".into(), num: String::new() });
        p.add(l, Kind::Wall { a: p2(1000.0, 7000.0), b: p2(9000.0, 7000.0), t: 200.0, h: 3600.0, wt: WallType::Int200 });
        let x = if l == 3 { 6000.0 } else { 4000.0 };
        p.add(l, Kind::Equip { p: p2(x, 4000.0), w: 2000.0, d: 1000.0, h: 1800.0, rot: 0.0, et: EquipType::Ahu, name: format!("AHU-{}", l + 1) });
    }
    p.add(2, Kind::Duct { a: p2(20_000.0, 14_000.0), b: p2(22_000.0, 14_000.0), w: 400.0, h: 300.0, z: 2800.0, sys: DuctSys::Supply });
    let out = export_pdf(&p, &ascii());
    let details: Vec<(usize, &Sheet)> = out.sheets.iter().enumerate().filter(|(_, s)| matches!(s.kind, SheetKind::MechDetail { .. })).collect();
    assert_eq!(details.len(), 2, "{:?}", out.sheets);
    assert!(details[0].1.title.contains("1F-3F SAME") && details[0].1.title.contains("MECH"), "{}", details[0].1.title);
    assert!(details[1].1.title.contains("4F") && !details[1].1.title.contains("SAME"), "{}", details[1].1.title);
    let pages = page_streams(&out.bytes);
    let t = texts(&pages[details[0].0]);
    assert!(t.contains(&"SCALE: 1:50".to_string()), "{t:?}");
    assert!(t.iter().any(|x| x.starts_with("AHU-1 2000x1000")), "{t:?}");
    assert!(!t.iter().any(|x| x.starts_with("AHU-4")), "only its own level: {t:?}");
    // the wall of the room is drawn: 8,000 mm at 1:50 = 160 mm = 453.54 pt
    assert!(has_len(&pages[details[0].0], 453.54), "the room wall");
    // no room: the two units' outline 3000..7000 x 3500..4500 + 1,000 mm
    let mut q = building(24_500.0, 16_500.0);
    q.add(0, Kind::Equip { p: p2(4000.0, 4000.0), w: 2000.0, d: 1000.0, h: 1800.0, rot: 0.0, et: EquipType::Ahu, name: "A".into() });
    q.add(0, Kind::Equip { p: p2(6000.0, 4000.0), w: 2000.0, d: 1000.0, h: 1800.0, rot: 0.0, et: EquipType::Fan, name: "B".into() });
    let plan = sheet_plan(&q, &ascii());
    assert_eq!(plan.details.len(), 1);
    assert_eq!(plan.details[0].area, [2000.0, 2500.0, 8000.0, 5500.0]);
    // no equipment: no detail sheet
    let none = export_pdf(&building(24_500.0, 16_500.0), &ascii());
    assert!(!none.sheets.iter().any(|s| matches!(s.kind, SheetKind::MechDetail { .. })));
}

/// `views/plan.png` of the delivery bundle is the first level only: a duct on 2F alone
/// leaves the picture of 1F blank where the old one drew it.
#[test]
fn v9_bundle_plan_png_is_one_level() {
    let mut p = building(24_500.0, 16_500.0);
    p.levels.push(Level { name: "2F".into(), elev: 4000.0, height: 4000.0 });
    let a = crate::autobim::render_plan_png(&p, 0, 320, 200);
    p.add(1, Kind::Duct { a: p2(2000.0, 8000.0), b: p2(22000.0, 8000.0), w: 400.0, h: 300.0, z: 2800.0, sys: DuctSys::Supply });
    let b = crate::autobim::render_plan_png(&p, 0, 320, 200);
    assert_eq!(a, b, "2F is not drawn on the 1F picture");
    let c = crate::autobim::render_plan_png(&p, 1, 320, 200);
    assert_ne!(a, c);
}

/// Two storeys whose names differ only in Hangul (1층, 지하1층) are both '1(KR)' in the
/// ASCII mode: the detail title adds each one's floor height, and a basement floor is
/// 'FL-3900', not 'FL+-3900'.
#[test]
fn v9_basement_names_stay_apart_in_ascii() {
    let mut p = building(24_500.0, 16_500.0);
    p.levels[0].name = "1층".into();
    p.levels.push(Level { name: "지하1층".into(), elev: -3900.0, height: 3900.0 });
    for l in 0..2 {
        p.add(l, Kind::Equip { p: p2(4000.0, 4000.0), w: 2000.0, d: 1000.0, h: 1800.0, rot: 0.0, et: EquipType::Ahu, name: "A".into() });
    }
    let out = export_pdf(&p, &ascii());
    let titles: Vec<&str> = out.sheets.iter().map(|s| s.title.as_str()).collect();
    let detail = titles.iter().find(|t| t.starts_with("MECH DETAIL: ")).expect("a detail sheet");
    // lowest first: 지하1층 (-3900) then 1층 (0), one run of the same layout
    assert_eq!(*detail, "MECH DETAIL: EQUIPMENT 1(KR)[FL-3900]-1(KR)[FL+0] SAME");
    let all: Vec<String> = page_streams(&out.bytes).iter().flat_map(|s| texts(s)).collect();
    assert!(all.iter().any(|t| t == "PLAN: 1(KR) (FL-3900)"), "{all:?}");
    assert!(!all.iter().any(|t| t.contains("FL+-")), "no 'FL+-'");
    // a name that stays whole in ASCII gets no height
    assert_eq!(detail_levels(&building(24_500.0, 16_500.0), &[0], PdfTextMode::Base14Ascii), "1F");
    assert_eq!(fl_text(-0.2), "FL+0");
    assert_eq!(fl_text(3900.0), "FL+3900");
}

// ---------------------------------------------------------------------------
// 5B-2 V9 sections: the cut (`section_cuts`), the faces (`section_faces`, v2-clip's
// `clip_faces` on `element_solids`), the depth and the A-A / B-B lines on the plans
// ---------------------------------------------------------------------------

/// The closed polygons of a stream: (fill, stroke, op, [x0, y0, x1, y1]) in drawing order.
fn polys(stream: &str) -> Vec<(String, String, String, [f64; 4])> {
    let (mut fill, mut stroke) = (String::new(), String::new());
    let mut out = vec![];
    for l in stream.lines() {
        if let Some(c) = l.strip_suffix(" rg") {
            fill = c.to_string();
        } else if let Some(c) = l.strip_suffix(" RG") {
            stroke = c.to_string();
        } else if let Some((path, op)) = l.rsplit_once(" h ") {
            let v: Vec<f64> = path.split(' ').filter_map(|x| x.parse().ok()).collect();
            let (xs, ys): (Vec<f64>, Vec<f64>) = v.chunks(2).map(|c| (c[0], c[1])).unzip();
            let lo = |v: &[f64]| v.iter().fold(f64::MAX, |a, b| a.min(*b));
            let hi = |v: &[f64]| v.iter().fold(f64::MIN, |a, b| a.max(*b));
            out.push((fill.clone(), stroke.clone(), op.to_string(), [lo(&xs), lo(&ys), hi(&xs), hi(&ys)]));
        }
    }
    out
}

/// By hand: `building` 24,500 x 16,500 has its middle at x 12,250, y 8,250 (column faces).
/// Alone, A-A cuts at y = 8,250 and B-B at x = 12,250. A 300 thick wall along x at y =
/// 8,250 holds the cut: 8,250 + 500 = 8,750 (toward +y, where A-A looks) is 500 > 150 from
/// it. A 200 thick wall along y at x = 12,200 holds B-B (50 < 100): B-B looks to -x, so
/// 12,250 - 500 = 11,750, 450 >= 100 from it. A wall across the cut does not move it. A
/// second wall along y at x = 11,800 (t 200, 50 < 100 from 11,750) sends it on to 11,250
/// (550 from it): the search goes on while the new place is in a wall too.
#[test]
fn v9_section_cut_leaves_the_walls_along_it() {
    let mut p = building(24_500.0, 16_500.0);
    assert_eq!(section_cuts(&p, [0.0; 4]), [8250.0, 12250.0]);
    p.add(0, Kind::Wall { a: p2(2000.0, 8250.0), b: p2(10_000.0, 8250.0), t: 300.0, h: 3000.0, wt: WallType::Int200 });
    p.add(0, Kind::Wall { a: p2(12_200.0, 2000.0), b: p2(12_200.0, 9000.0), t: 200.0, h: 3000.0, wt: WallType::Int200 });
    // across A-A (along y at x = 5,000): it is cut, it does not move the cut
    p.add(0, Kind::Wall { a: p2(5000.0, 2000.0), b: p2(5000.0, 14_000.0), t: 200.0, h: 3000.0, wt: WallType::Int200 });
    assert_eq!(section_cuts(&p, [0.0; 4]), [8750.0, 11_750.0]);
    p.add(0, Kind::Wall { a: p2(11_800.0, 2000.0), b: p2(11_800.0, 9000.0), t: 200.0, h: 3000.0, wt: WallType::Int200 });
    assert_eq!(section_cuts(&p, [0.0; 4]), [8750.0, 11_250.0]);
    // no walls or columns: the middle of what is drawn
    assert_eq!(section_cuts(&Project::blank(), [0.0, 0.0, 10_000.0, 4000.0]), [2000.0, 5000.0]);
}

/// A-A at y = 8,250 looks to +y over 8,250..14,250: a duct at y = 10,000 shows (its face
/// at y 9,800), one at y = 15,000 is past the depth, one at y = 5,000 is behind the cut.
/// Each duct is 400 x 300 along x from 2,000 to 12,000 at z = 2,800 (supply blue, return
/// and exhaust in their colours), so it shows as one face 10,000 x 300 mm.
#[test]
fn v9_section_sees_six_metres_past_the_cut() {
    let mut p = building(24_500.0, 16_500.0);
    let duct = |y: f32, sys: DuctSys| Kind::Duct { a: p2(2000.0, y), b: p2(12_000.0, y), w: 400.0, h: 300.0, z: 2800.0, sys };
    p.add(0, duct(10_000.0, DuctSys::Supply));
    p.add(0, duct(15_000.0, DuctSys::Return));
    p.add(0, duct(5000.0, DuctSys::Exhaust));
    let (faces, rep) = section_faces(&p, SectionAxis::LongitudinalX, 8250.0);
    assert_eq!(rep.open, 0);
    let ids: std::collections::HashSet<u64> = faces.iter().map(|f| f.id).collect();
    let id_of = |y: f32| p.elements.iter().find(|e| matches!(&e.kind, Kind::Duct { a, .. } if a.y == y)).unwrap().id;
    assert!(ids.contains(&id_of(10_000.0)));
    assert!(!ids.contains(&id_of(15_000.0)), "past the 6,000 mm depth");
    assert!(!ids.contains(&id_of(5000.0)), "behind the cut");
    // only faces toward the viewer (to -y), far ones first
    assert!(faces.iter().all(|f| f.n.y < -0.01));
    let d: Vec<f32> = faces.iter().map(|f| f.pts.iter().map(|q| q.y).sum::<f32>() / f.pts.len() as f32).collect();
    assert!(d.windows(2).all(|w| w[0] >= w[1]), "far first: {d:?}");
    // on the sheet: the supply duct's face, 10,000 x 300 mm at 1:100 = 283.46 x 8.50 pt
    let out = export_pdf(&p, &ascii());
    let si = out.sheets.iter().position(|s| matches!(s.kind, SheetKind::Section(SectionAxis::LongitudinalX))).unwrap();
    let page = &page_streams(&out.bytes)[si];
    let (r, g, b) = duct_rgb(DuctSys::Supply);
    let blue = format!("{r:.3} {g:.3} {b:.3}");
    let faces: Vec<[f64; 4]> = polys(page).into_iter().filter(|p| p.1 == blue && p.2 == "B").map(|p| p.3).collect();
    assert!(faces.iter().any(|f| (f[2] - f[0] - 283.46).abs() < 0.03 && (f[3] - f[1] - 8.50).abs() < 0.03), "{faces:?}");
    let (r, g, b) = duct_rgb(DuctSys::Return);
    assert!(polys(page).iter().all(|p| p.1 != format!("{r:.3} {g:.3} {b:.3}")), "no return duct");
    // its label, not the others'
    let t = texts(page);
    assert_eq!(t.iter().filter(|x| x.contains(" BOP+")).count(), 1, "{t:?}");
    assert!(t.contains(&"SECTION A-A: Y = 8250 mm, DEPTH 6000 mm".to_string()), "{t:?}");
}

/// A far wall is drawn before a nearer cut: the duct cut at the section (its grey face) is
/// painted after the wall face behind it, so it is not hidden.
#[test]
fn v9_section_paints_far_to_near() {
    let mut p = building(24_500.0, 16_500.0);
    p.add(0, Kind::Wall { a: p2(1000.0, 12_000.0), b: p2(20_000.0, 12_000.0), t: 200.0, h: 3000.0, wt: WallType::Int200 });
    p.add(0, Kind::Duct { a: p2(2000.0, 8000.0), b: p2(2000.0, 9000.0), w: 400.0, h: 300.0, z: 2800.0, sys: DuctSys::Supply });
    let out = export_pdf(&p, &ascii());
    let si = out.sheets.iter().position(|s| matches!(s.kind, SheetKind::Section(SectionAxis::LongitudinalX))).unwrap();
    let all = polys(&page_streams(&out.bytes)[si]);
    let wall = all.iter().position(|p| p.1 == "0.250 0.270 0.320" && p.2 == "B").expect("the wall face");
    let cut = all.iter().position(|p| p.0 == "0.620 0.640 0.670" && p.2 == "f").expect("the duct's cut face");
    assert!(wall < cut, "the wall {wall} before the cut {cut}");
    // the duct across the cut, 400 x 300: a grey face 400 x 300 mm = 11.34 x 8.50 pt at 1:100
    let c = all[cut].3;
    assert!((c[2] - c[0] - 11.34).abs() < 0.03 && (c[3] - c[1] - 8.50).abs() < 0.03, "{c:?}");
}

/// The plans show where the sections cut: A at both ends of y = 8,250, B at both ends of
/// x = 12,250, inside the drawing; without sections, no letters.
#[test]
fn v9_plans_mark_the_cuts() {
    let p = building(24_500.0, 16_500.0);
    let out = export_pdf(&p, &ascii());
    let plan = &page_streams(&out.bytes)[0];
    let letters: Vec<(f64, f64, String)> = tj(plan).into_iter().filter(|t| t.4 == "A" || t.4 == "B").map(|t| (t.2, t.3, t.4)).collect();
    assert_eq!(letters.iter().filter(|l| l.2 == "A").count(), 2, "{letters:?}");
    assert_eq!(letters.iter().filter(|l| l.2 == "B").count(), 2, "{letters:?}");
    let view = sheet_plan(&p, &ascii()).plan_view;
    let (_, ay) = view.map(0.0, 8250.0);
    let (bx, _) = view.map(12_250.0, 0.0);
    // the letters sit 3 pt under and 2.5 pt left of the line end (A) or left of the tick (B)
    assert!(letters.iter().filter(|l| l.2 == "A").all(|l| (l.1 - (ay - 3.0 - 4.8)).abs() < 0.03), "{letters:?} {ay}");
    assert!(letters.iter().filter(|l| l.2 == "B").all(|l| (l.0 - (bx - 2.5 + 4.8)).abs() < 0.03), "{letters:?} {bx}");
    let c = view.clip;
    assert!(letters.iter().all(|l| l.0 > c[0] && l.0 < c[2] && l.1 > c[1] && l.1 < c[3]), "inside: {letters:?}");
    // 20,700 deep fills A3 at 1:100 (207 + 16 = 223 <= 225.0 mm): 1,500 mm past the
    // building is 15 mm, more than the 9 mm left, so B-B's ends stop 12 pt inside
    let tall = building(24_500.0, 20_700.0);
    let v = sheet_plan(&tall, &ascii()).plan_view;
    assert_eq!(v.denom, 100);
    let t = tj(&page_streams(&export_pdf(&tall, &ascii()).bytes)[0]);
    let bs: Vec<f64> = t.iter().filter(|t| t.4 == "B").map(|t| t.3).collect();
    assert_eq!(bs.len(), 2);
    // the letter is 3 pt under the end: 12 - 3 = 9 pt over the bottom, 12 + 3 under the top
    assert!(bs.iter().any(|y| (y - (v.clip[1] + 9.0)).abs() < 0.03) && bs.iter().any(|y| (y - (v.clip[3] - 15.0)).abs() < 0.03), "{bs:?} {:?}", v.clip);
    let none = export_pdf(&p, &PdfPlotExtOptions { include_sections: false, ..ascii() });
    assert!(!tj(&page_streams(&none.bytes)[0]).iter().any(|t| t.4 == "A" || t.4 == "B"));
}
