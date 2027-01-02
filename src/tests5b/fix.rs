//! 5B-2 V9 fix: sections label only the ducts and pipes they cut or see (cut ones first,
//! the hidden ones counted), B-B moves toward where it looks, the slab only under the
//! building, the mechanical detail is the room and 1,000 mm with the plan's labels, the
//! labels keep 1.2 pt apart and leave the lines. Expected values are worked by hand.
use super::tests5b_v10::{page_streams, tj};
use super::*;
use crate::model::{EquipType, Level, WallType};

fn ascii() -> PdfPlotExtOptions {
    PdfPlotExtOptions { text_mode: PdfTextMode::Base14Ascii, ..Default::default() }
}

fn texts(stream: &str) -> Vec<String> {
    tj(stream).into_iter().map(|t| t.4).collect()
}

/// Columns (500 x 500) at the four corners, faces 0..`w` and 0..`d`, one wall between the
/// first two (as in the V9 tests): A-A cuts at y = d / 2, B-B at x = w / 2.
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

fn section_page(p: &Project, axis: SectionAxis) -> String {
    let out = export_pdf(p, &ascii());
    let i = out.sheets.iter().position(|s| matches!(s.kind, SheetKind::Section(a) if a == axis)).unwrap();
    page_streams(&out.bytes)[i].clone()
}

fn duct_at(y: f32) -> Kind {
    Kind::Duct { a: p2(2000.0, y), b: p2(12_000.0, y), w: 400.0, h: 300.0, z: 2800.0, sys: DuctSys::Supply }
}

/// A-A (y = 8,250, looking to +y) and a wall along x at y = 11,000 (200 thick, 3,000 high,
/// x 1,000..20,000). The same duct (400 x 300, x 2,000..12,000, z 2,800: 2,650..2,950):
/// at y = 10,000 it is before the wall, seen, its face the box [2,000, 2,650, 12,000,
/// 2,950]; at y = 12,000 it is behind the wall (every sample point, e.g. its middle (7,000,
/// 2,800), is inside the wall face 1,000..20,000 x 0..3,000 nearer by 1,100 mm): not
/// labelled, counted once. With no wall the one at 12,000 is seen again.
#[test]
fn fix_section_hides_the_duct_behind_a_wall() {
    let wall = Kind::Wall { a: p2(1000.0, 11_000.0), b: p2(20_000.0, 11_000.0), t: 200.0, h: 3000.0, wt: WallType::Int200 };
    let seen_of = |p: &Project, id: u64| {
        let (faces, _) = section_faces(p, SectionAxis::LongitudinalX, 8250.0);
        assert!(faces.iter().any(|f| f.id == id), "its faces are in the band");
        section_seen(&faces, SectionAxis::LongitudinalX, 8250.0, |x| x == id).get(&id).copied()
    };
    // before the wall
    let mut p = building(24_500.0, 16_500.0);
    p.add(0, wall.clone());
    let id = p.add(0, duct_at(10_000.0));
    let (cut, b) = seen_of(&p, id).expect("seen");
    assert!(!cut);
    for (g, w) in b.iter().zip([2000.0, 2650.0, 12_000.0, 2950.0]) {
        assert!((g - w).abs() < 0.5, "{b:?}");
    }
    let t = texts(&section_page(&p, SectionAxis::LongitudinalX));
    assert!(t.contains(&"SA BOP+2650".to_string()), "{t:?}");
    assert!(!t.iter().any(|x| x.contains("HIDDEN")), "{t:?}");
    // behind the wall
    let mut q = building(24_500.0, 16_500.0);
    q.add(0, wall);
    let id = q.add(0, duct_at(12_000.0));
    assert_eq!(seen_of(&q, id), None);
    let t = texts(&section_page(&q, SectionAxis::LongitudinalX));
    assert!(!t.iter().any(|x| x.contains(" BOP+")), "{t:?}");
    assert!(t.contains(&"1 HIDDEN DUCTS AND PIPES NOT LABELLED".to_string()), "{t:?}");
    // no wall: seen
    let mut r = building(24_500.0, 16_500.0);
    let id = r.add(0, duct_at(12_000.0));
    assert!(seen_of(&r, id).is_some());
}

/// A duct along y at x = 3,000 (y 7,000..9,500) crosses A-A at 8,250: cut. A duct along x
/// at y = 10,000 is only seen. The cut one is labelled first though it was added last.
#[test]
fn fix_section_labels_the_cut_first() {
    let mut p = building(24_500.0, 16_500.0);
    p.add(0, duct_at(10_000.0));
    let cut = p.add(0, Kind::Duct { a: p2(3000.0, 7000.0), b: p2(3000.0, 9500.0), w: 400.0, h: 300.0, z: 2800.0, sys: DuctSys::Exhaust });
    let (faces, _) = section_faces(&p, SectionAxis::LongitudinalX, 8250.0);
    assert!(section_seen(&faces, SectionAxis::LongitudinalX, 8250.0, |x| x == cut)[&cut].0, "cut");
    let t = texts(&section_page(&p, SectionAxis::LongitudinalX));
    let ea = t.iter().position(|x| x == &format!("{} BOP+2650", duct_code(DuctSys::Exhaust))).expect("the cut one");
    let sa = t.iter().position(|x| x == "SA BOP+2650").expect("the seen one");
    assert!(ea < sa, "{t:?}");
}

/// The slab is drawn thick only over the building: 24,500 mm across A-A at 1:100 = 245 mm
/// = 694.49 pt from x = 0, 16,500 across B-B = 467.72 pt from y = 0, on 2F too (no walls
/// there: the building of all storeys). The dashed datum line still runs the whole width.
#[test]
fn fix_section_slab_only_under_the_building() {
    let mut p = building(24_500.0, 16_500.0);
    p.levels.push(Level { name: "2F".into(), elev: 4000.0, height: 4000.0 });
    let plan = sheet_plan(&p, &ascii());
    for (k, axis, w) in [(0, SectionAxis::LongitudinalX, 694.49), (1, SectionAxis::TransverseY, 467.72)] {
        let page = section_page(&p, axis);
        let v = &plan.sec_views[k];
        let slabs: Vec<Vec<f64>> = page
            .lines()
            .filter_map(|l| l.strip_suffix(" re B"))
            .map(|l| l.split(' ').filter_map(|x| x.parse().ok()).collect::<Vec<f64>>())
            // the slabs, not the title block
            .filter(|v| v.len() == 4 && v[3] < 20.0)
            .collect();
        assert_eq!(slabs.len(), 2, "{slabs:?}");
        let x0 = v.map(0.0, 0.0).0;
        for s in &slabs {
            assert!((s[2] - w).abs() < 0.02 && (s[0] - x0).abs() < 0.02, "{s:?} {x0}");
            let top = format!("{:.2} {:.2} m {:.2} {:.2} l S", v.clip[0], s[1] + s[3], v.clip[2], s[1] + s[3]);
            assert!(page.contains(&top), "the datum line {top}");
        }
    }
}

/// The room 1,000..9,000 x 1,000..7,000 and 1,000 mm round it: [0, 0, 10,000, 8,000]. At
/// 1:20 that is 500 x 400 mm, too big for A3; at 1:50 200 x 160 mm = 566.93 x 453.54 pt,
/// the clip. The plan's labels: `SA 400x300 BOP+2650`, `HWS DN50 FL+2600`; the head (a
/// 3.2 pt circle) and the diffuser (600 mm = 34.02 pt) are drawn; a duct at x 20,000 is
/// out. A Hangul room name is marked (KR) in the ASCII title.
#[test]
fn fix_detail_is_the_room_and_a_metre() {
    let mut p = building(24_500.0, 16_500.0);
    p.add(0, Kind::Room { a: p2(1000.0, 1000.0), b: p2(9000.0, 7000.0), name: "기계실".into(), num: String::new() });
    p.add(0, Kind::Equip { p: p2(4000.0, 4000.0), w: 2000.0, d: 1000.0, h: 1800.0, rot: 0.0, et: EquipType::Ahu, name: "AHU-1".into() });
    p.add(0, Kind::Duct { a: p2(2000.0, 6000.0), b: p2(8000.0, 6000.0), w: 400.0, h: 300.0, z: 2800.0, sys: DuctSys::Supply });
    p.add(0, Kind::Pipe { a: p2(2000.0, 1500.0), b: p2(8000.0, 1500.0), dia: 50.0, z: 2600.0, sys: PipeSys::HwSupply });
    p.add(0, Kind::Sprinkler { p: p2(3000.0, 2500.0), z: 2900.0 });
    p.add(0, Kind::Terminal { p: p2(6000.0, 2500.0), size: 600.0, flow: 450.0, z: 2800.0, sys: DuctSys::Supply });
    p.add(0, Kind::Duct { a: p2(20_000.0, 14_000.0), b: p2(22_000.0, 14_000.0), w: 400.0, h: 300.0, z: 2800.0, sys: DuctSys::Return });
    let plan = sheet_plan(&p, &ascii());
    assert_eq!(plan.details.len(), 1);
    let d = &plan.details[0];
    assert_eq!(d.shown, [0.0, 0.0, 10_000.0, 8000.0]);
    assert_eq!(d.view.denom, 50);
    let c = d.view.clip;
    assert!((c[2] - c[0] - 566.93).abs() < 0.02 && (c[3] - c[1] - 453.54).abs() < 0.02, "{c:?}");
    assert_eq!(d.view.map(0.0, 0.0), (c[0], c[1]));
    let out = export_pdf(&p, &ascii());
    let i = out.sheets.iter().position(|s| matches!(s.kind, SheetKind::MechDetail { .. })).unwrap();
    assert!(out.sheets[i].title.contains("ROOM(KR)") || out.sheets[i].title.contains("(KR)"), "{}", out.sheets[i].title);
    let page = &page_streams(&out.bytes)[i];
    let t = texts(page);
    for want in ["SA 400x300 BOP+2650", "HWS DN50 FL+2600", "450CMH"] {
        assert!(t.contains(&want.to_string()), "{want}: {t:?}");
    }
    assert!(!t.iter().any(|x| x.starts_with("RA ")), "the far duct is out: {t:?}");
    assert!(!t.iter().any(|x| x.contains("OMITTED")), "nothing left out: {t:?}");
    let h = d.view.map(3000.0, 2500.0);
    assert!(page.contains(&format!("{:.2} {:.2} m ", h.0 + 3.2, h.1)), "the head");
    let (a, b) = (d.view.map(5700.0, 2200.0), d.view.map(6300.0, 2800.0));
    assert!((b.0 - a.0 - 34.02).abs() < 0.02);
    assert!(page.contains(&format!("{:.2} {:.2} m {:.2} {:.2} l", a.0, a.1, b.0, a.1)), "the diffuser");
}

/// `SAN DN40 FL+150` in Courier 5 pt is 15 x 3 = 45 pt wide: at (100, 100) its box is
/// [100, 98.9, 145, 103.9]. A label at x 145.5 (0.5 pt away, under the 1.2 pt gap) goes to
/// its next place (200); one at 146.3 (1.3 pt) may stay.
#[test]
fn fix_labels_keep_a_gap() {
    let lab = |cands: Vec<(f64, f64)>| Label { cands, text: "HWR DN50 FL+2600".into(), font: "F2", size: 5.0, rgb: (0.0, 0.0, 0.0) };
    let mut s = PdfStream::new();
    let mut pl = LabelPlacer::new([0.0, 0.0, 500.0, 500.0]);
    let first = Label { cands: vec![(100.0, 100.0)], text: "SAN DN40 FL+150".into(), font: "F2", size: 5.0, rgb: (0.0, 0.0, 0.0) };
    assert!((text_w(&first.text, 5.0, "F2", PdfTextMode::Base14Ascii) - 45.0).abs() < 1e-9);
    assert!(pl.put(&mut s, &first, PdfTextMode::Base14Ascii));
    assert!(pl.put(&mut s, &lab(vec![(145.5, 100.0), (200.0, 100.0)]), PdfTextMode::Base14Ascii));
    let xs: Vec<f64> = tj(&s.buf).iter().map(|t| t.2).collect();
    assert_eq!(xs, vec![100.0, 200.0]);
    let mut s = PdfStream::new();
    let mut pl = LabelPlacer::new([0.0, 0.0, 500.0, 500.0]);
    pl.put(&mut s, &first, PdfTextMode::Base14Ascii);
    pl.put(&mut s, &lab(vec![(146.3, 100.0), (300.0, 100.0)]), PdfTextMode::Base14Ascii);
    assert_eq!(tj(&s.buf).iter().map(|t| t.2).collect::<Vec<_>>(), vec![100.0, 146.3]);
}

/// A line at y = 100 across [0, 300]: a label at (50, 99) (box y 97.9..102.9) crosses it,
/// so (50, 110) is taken, with no white box. With both places on the line, the first is
/// taken on a white box padded 0.6 pt: [49.4, 97.3, 95.6, 103.5]. A small thing (a 10 x 3
/// box at (60, 99)) wholly under that box keeps the white box off: the label goes plain.
#[test]
fn fix_labels_leave_the_lines() {
    let lab = |cands: Vec<(f64, f64)>| Label { cands, text: "SAN DN40 FL+150".into(), font: "F2", size: 5.0, rgb: (0.0, 0.0, 0.0) };
    let a = PdfTextMode::Base14Ascii;
    let mut s = PdfStream::new();
    s.line(0.0, 100.0, 300.0, 100.0);
    let mut pl = LabelPlacer::new([0.0, 0.0, 500.0, 500.0]);
    pl.learn_lines(&s.buf);
    pl.put(&mut s, &lab(vec![(50.0, 99.0), (50.0, 110.0)]), a);
    assert_eq!(tj(&s.buf)[0].3, 110.0);
    assert_eq!(pl.backed, 0);
    // every place on the line: a white box
    let mut s = PdfStream::new();
    s.line(0.0, 100.0, 300.0, 100.0);
    let mut pl = LabelPlacer::new([0.0, 0.0, 500.0, 500.0]);
    pl.learn_lines(&s.buf);
    pl.put(&mut s, &lab(vec![(50.0, 99.0), (150.0, 99.0)]), a);
    assert_eq!(pl.backed, 1);
    assert!(s.buf.contains("1.000 1.000 1.000 rg\n49.40 97.30 46.20 6.20 re f\n"), "{}", s.buf);
    assert_eq!(tj(&s.buf)[0].2, 50.0);
    // a small thing under it: no white box
    let mut s = PdfStream::new();
    s.line(0.0, 100.0, 300.0, 100.0);
    s.rect_stroke(60.0, 99.0, 10.0, 3.0);
    let mut pl = LabelPlacer::new([0.0, 0.0, 500.0, 500.0]);
    pl.learn_lines(&s.buf);
    assert!(pl.put(&mut s, &lab(vec![(50.0, 99.0)]), a));
    assert_eq!(pl.backed, 0);
    assert!(!s.buf.contains(" re f\n"));
}

/// A pipe seen in A-A (x 2,000..12,000 at y 10,000, DN50, centre 2,600 above the floor)
/// reads as on the plans: `HWS DN50 FL+2600`, never `CL+`.
#[test]
fn fix_section_pipe_reads_fl() {
    let mut p = building(24_500.0, 16_500.0);
    p.add(0, Kind::Pipe { a: p2(2000.0, 10_000.0), b: p2(12_000.0, 10_000.0), dia: 50.0, z: 2600.0, sys: PipeSys::HwSupply });
    let t = texts(&section_page(&p, SectionAxis::LongitudinalX));
    assert!(t.contains(&"HWS DN50 FL+2600".to_string()), "{t:?}");
    assert!(!t.iter().any(|x| x.contains("CL+")), "{t:?}");
}
