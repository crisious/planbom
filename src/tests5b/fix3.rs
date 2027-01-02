//! 5B-2 fix 3: a tag table wider than the paper goes on in column groups (the storey
//! column in each), its text never under the schedule's smallest, and a tag longer than
//! the paper cut with '...' and counted; room tags as the drawing writes them, columns in
//! reading order; a BWO number without a leader only where its own mark is nearest, no
//! leader too short to see and no label over a mark; section strips cut on a shared grid;
//! the MCP argument errors in words; and the reviewer's mutants 951, 953 and 964.
use super::tests5b_v10::{page_streams, tj};
use super::*;
use crate::model::{EquipType, Level, WallType};
use std::collections::BTreeMap;

fn ascii() -> PdfPlotExtOptions {
    PdfPlotExtOptions { text_mode: PdfTextMode::Base14Ascii, ..Default::default() }
}

fn only_details() -> PdfPlotExtOptions {
    PdfPlotExtOptions { include_sections: false, include_spool_iso: false, include_sld: false, include_riser: false, include_schedule: false, ..ascii() }
}

/// Each page's size from its MediaBox, in order.
fn media(pdf: &[u8]) -> Vec<(f64, f64)> {
    let s = String::from_utf8_lossy(pdf);
    s.match_indices("/MediaBox [0 0 ")
        .map(|(i, m)| {
            let rest = &s[i + m.len()..];
            let v: Vec<f64> = rest[..rest.find(']').unwrap()].split_whitespace().map(|x| x.parse().unwrap()).collect();
            (v[0], v[1])
        })
        .collect()
}

/// The tag of unit `i` on storey `l`, `len` long: 'FCU-01-07-' and 'X' after it.
fn tag(l: usize, i: usize, len: usize) -> String {
    let mut t = format!("FCU-{:02}-{:02}-", l + 1, i + 1);
    while t.len() < len {
        t.push('X');
    }
    t
}

/// `storeys` storeys with the room MECH 0..40,000 x 0..16,000 and `units` FCUs in rows
/// of ten, each storey's tags its own, `len` long; unit 0 of 1F `long` long where given.
fn wide(units: usize, len: usize, storeys: usize, long: Option<usize>) -> Project {
    let mut p = Project::blank();
    p.levels = (0..storeys).map(|i| Level { name: format!("{}F", i + 1), elev: 4000.0 * i as f32, height: 4000.0 }).collect();
    for l in 0..storeys {
        p.add(l, Kind::Room { a: p2(0.0, 0.0), b: p2(40_000.0, 16_000.0), name: "MECH".into(), num: String::new() });
        for i in 0..units {
            let n = if l == 0 && i == 0 { long.unwrap_or(len) } else { len };
            let (x, y) = (1500.0 + 3800.0 * (i % 10) as f32, 1500.0 + 3800.0 * (i / 10) as f32);
            p.add(l, Kind::Equip { p: p2(x, y), w: 1000.0, d: 600.0, h: 400.0, rot: 0.0, et: EquipType::Fcu, name: tag(l, i, n) });
        }
    }
    p
}

/// What the table sheets of a model show: every tag of the model in a cell exactly once
/// (or, cut, its start and '...'), each cell inside the drawing area and every text inside
/// the frame, no continuation sheet of one row, no text under 6.5 pt; the cut count.
fn check_table(p: &Project, units: usize, storeys: usize) -> (usize, usize) {
    let out = export_pdf(p, &only_details());
    let pages = page_streams(&out.bytes);
    let sizes = media(&out.bytes);
    let tags: Vec<String> = p.elements.iter().filter_map(|e| if let Kind::Equip { name, .. } = &e.kind { Some(name.clone()) } else { None }).collect();
    assert_eq!(tags.len(), units * storeys);
    let names: Vec<String> = (1..=storeys).map(|i| format!("{i}F")).collect();
    let mut seen: BTreeMap<String, usize> = BTreeMap::new();
    let mut cut = 0;
    let mut more = 0;
    for (i, sh) in out.sheets.iter().enumerate() {
        let tags_sheet = matches!(sh.kind, SheetKind::MechTags { .. });
        if !tags_sheet && !matches!(sh.kind, SheetKind::MechDetail { .. }) {
            continue;
        }
        more += usize::from(tags_sheet);
        let (pw, ph) = sizes[i];
        let da = drawing_area(pw, ph);
        let frame = 13.0 * MM_TO_PT;
        let mut rows = 0;
        // the table's lines (its grey) inside the drawing area: no row under it (mutant 953)
        let mut grey = false;
        for l in pages[i].lines() {
            grey = if l.ends_with(" RG") { l == "0.700 0.730 0.780 RG" } else { grey };
            let v: Vec<f64> = l.strip_suffix(" re S").map(|r| r.split_whitespace().map(|x| x.parse().unwrap()).collect()).unwrap_or_default();
            if grey && v.len() == 4 {
                assert!(v[0] >= da[0] - 0.01 && v[0] + v[2] <= da[2] + 0.01 && v[1] >= da[1] - 0.01 && v[1] + v[3] <= da[3] + 0.01, "{}: row {v:?} off the drawing area {da:?}", sh.title);
            }
        }
        for (font, size, x, y, t) in tj(&pages[i]) {
            let w = text_w(&t, size, &font, PdfTextMode::Base14Ascii);
            assert!(x >= frame - 0.01 && x + w <= pw - frame + 0.01 && y >= frame && y + size <= ph - frame, "{}: '{t}' at {x:.1},{y:.1} off the frame", sh.title);
            let cell = tags.contains(&t) || t.contains("...") || names.contains(&t) || t.starts_with("FCU ") || t.starts_with("TAGS BY STOREY");
            if !cell || font != "F2" && !t.starts_with("TAGS") {
                continue;
            }
            assert!(size >= 6.5, "{t}: {size} pt");
            assert!(x >= da[0] - 0.01 && x + w <= da[2] + 0.01 && y - 0.22 * size >= da[1] - 0.01 && y + 0.78 * size <= da[3] + 0.01, "{}: cell '{t}' at {x:.1},{y:.1} off the drawing area {da:?}", sh.title);
            if names.contains(&t) {
                rows += 1;
            } else if tags.contains(&t) {
                *seen.entry(t).or_insert(0) += 1;
            } else if let Some((head, tail)) = t.split_once("...") {
                // 5B-2 fix4: cut in the middle, so the cell still names one tag alone
                let of: Vec<&String> = tags.iter().filter(|g| g.starts_with(head) && g.ends_with(tail) && g.len() > head.len() + tail.len()).collect();
                assert_eq!(of.len(), 1, "{t}: {of:?}");
                cut += 1;
                *seen.entry(of[0].clone()).or_insert(0) += 1;
            }
        }
        if tags_sheet {
            assert!(rows >= 3.min(storeys), "{}: {rows} rows", sh.title);
        }
    }
    // the first storey's units are drawn on the detail with their size, not as a cell
    for t in &tags {
        assert_eq!(seen.get(t).copied().unwrap_or(0), 1, "{t} in {} cells", seen.get(t).copied().unwrap_or(0));
    }
    let note = out.notes.iter().find(|n| n.contains("...")).cloned();
    match cut {
        0 => assert!(note.is_none(), "{note:?}"),
        n => assert!(note.as_deref().is_some_and(|x| x.contains(&format!("{n}"))), "{note:?} for {n} cut"),
    }
    (cut, more)
}

/// The reviewer's K1: 30 units with tags of 24 characters do not fit the width: the
/// columns go in groups onto more sheets, and all 90 tags are in the table.
#[test]
fn fix3_tag_table_30_units_24_characters() {
    let (cut, more) = check_table(&wide(30, 24, 3, None), 30, 3);
    assert_eq!(cut, 0);
    assert!(more >= 1);
}

/// 12 units with tags of 40 characters.
#[test]
fn fix3_tag_table_12_units_40_characters() {
    let (cut, _) = check_table(&wide(12, 40, 3, None), 12, 3);
    assert_eq!(cut, 0);
}

/// 40 units over 20 storeys: rows and columns both go on, each sheet as full as it
/// holds and no row under the drawing area (reviewer mutant 953).
#[test]
fn fix3_tag_table_40_units_20_storeys() {
    let (cut, more) = check_table(&wide(40, 12, 20, None), 40, 20);
    assert_eq!(cut, 0);
    assert!(more >= 2, "{more}");
}

/// A tag of 180 characters (702 pt of 6.5 pt Courier) fits the A3 drawing whole, in a
/// column group of its own; one of 300 (1,170 pt) does not: cut with '...', counted in
/// the result notes, and still inside the drawing area.
#[test]
fn fix3_tag_table_180_character_tag() {
    let (cut, more) = check_table(&wide(2, 10, 3, Some(180)), 2, 3);
    assert_eq!(cut, 0);
    assert!(more >= 1);
    let (cut, _) = check_table(&wide(2, 10, 3, Some(300)), 2, 3);
    assert_eq!(cut, 1);
}

/// 3 units over 50 to 60 storeys, rows alone going on: every continuation sheet holds
/// at least three rows, never one left over.
#[test]
fn fix3_tag_table_no_sheet_of_one_row() {
    for n in 50..=60 {
        check_table(&wide(3, 10, n, None), 3, n);
    }
}

/// A BWO number whose near places are taken goes on a ring with a leader of at least
/// 1.5 pt: 'B123' is too wide for the ring's sides at 8 pt (a leader of 0) and its
/// corners (1.3 pt), so it goes above.
#[test]
fn fix3_no_leader_too_short_to_see() {
    let mut placer = LabelPlacer::new([0.0, 0.0, 200.0, 200.0]);
    placer.mark((100.0, 100.0));
    let mut s = PdfStream::new();
    let l = Label { text: "B123".into(), font: "F1", size: 5.5, rgb: (0.55, 0.10, 0.45), cands: Vec::new() };
    assert!(placer.put_far(&mut s, &l, (100.0, 100.0), 123, (0.0, 0.0), PdfTextMode::Base14Ascii));
    let line: Vec<f64> = s.buf.lines().find_map(|l| l.strip_suffix(" l S")).unwrap().split_whitespace().filter(|x| *x != "m").map(|x| x.parse().unwrap()).collect();
    let len = (line[2] - line[0]).hypot(line[3] - line[1]);
    assert!(len >= LEADER_MIN - 0.01, "{line:?}: {len}");
    assert!(line[3] > 100.0 + 5.0 && (line[2] - 100.0).abs() < 0.01, "{line:?}");
}

/// The texts of the one row of the table whose storey cell is `storey`, left to right.
fn table_row(out: &PdfExport, storey: &str) -> Vec<String> {
    let pages = page_streams(&out.bytes);
    for (i, sh) in out.sheets.iter().enumerate() {
        if !matches!(sh.kind, SheetKind::MechDetail { .. } | SheetKind::MechTags { .. }) {
            continue;
        }
        let x = tj(&pages[i]);
        if let Some(s) = x.iter().find(|t| t.0 == "F2" && t.4 == storey) {
            let mut row: Vec<&(String, f64, f64, f64, String)> = x.iter().filter(|t| t.0 == "F2" && (t.3 - s.3).abs() < 0.01 && t.2 >= s.2).collect();
            row.sort_by(|a, b| a.2.total_cmp(&b.2));
            return row.into_iter().map(|t| t.4.clone()).collect();
        }
    }
    Vec::new()
}

/// Units of one kind go in the table by the first storey's tag as it is read (FCU-1-2
/// before FCU-1-10), each storey's unit under its own by place; the heads numbered
/// 'FCU 1'.. (reviewer mutant 964).
#[test]
fn fix3_tag_columns_in_reading_order_and_numbered() {
    let mut p = Project::blank();
    p.levels = (0..2).map(|i| Level { name: format!("{}F", i + 1), elev: 4000.0 * i as f32, height: 4000.0 }).collect();
    for l in 0..2 {
        p.add(l, Kind::Room { a: p2(0.0, 0.0), b: p2(12_000.0, 6000.0), name: "MECH".into(), num: String::new() });
        for (x, n) in [(1000.0, 10), (5000.0, 2), (9000.0, 1)] {
            p.add(l, Kind::Equip { p: p2(x, 3000.0), w: 1000.0, d: 600.0, h: 400.0, rot: 0.0, et: EquipType::Fcu, name: format!("FCU-{}-{n}", l + 1) });
        }
    }
    let out = export_pdf(&p, &only_details());
    assert_eq!(table_row(&out, "1F"), vec!["1F", "FCU-1-1", "FCU-1-2", "FCU-1-10", "MECH"]);
    assert_eq!(table_row(&out, "2F"), vec!["2F", "FCU-2-1", "FCU-2-2", "FCU-2-10", "MECH"]);
    assert_eq!(table_row(&out, "STOREY"), vec!["STOREY", "FCU 1", "FCU 2", "FCU 3", "ROOM"]);
}

/// A room whose name is Hangul: the table writes its name and number each as the drawing
/// does ('1(KR) 1101'), not the two as one ('1 1101(KR)').
#[test]
fn fix3_room_tag_as_the_drawing_writes_it() {
    let mut p = Project::blank();
    p.levels = (0..2).map(|i| Level { name: format!("{}F", i + 1), elev: 4000.0 * i as f32, height: 4000.0 }).collect();
    for l in 0..2 {
        p.add(l, Kind::Room { a: p2(0.0, 0.0), b: p2(9000.0, 6000.0), name: "기계실1".into(), num: format!("{}101", l + 1) });
        p.add(l, Kind::Equip { p: p2(4000.0, 3000.0), w: 2000.0, d: 1000.0, h: 1800.0, rot: 0.0, et: EquipType::Ahu, name: "AHU-1".into() });
    }
    let out = export_pdf(&p, &only_details());
    let row = table_row(&out, "1F");
    assert!(row.contains(&"1(KR) 1101".to_string()), "{row:?}");
    assert!(table_row(&out, "2F").contains(&"1(KR) 2101".to_string()));
    assert!(!row.iter().any(|t| t.contains("1101(KR)")), "{row:?}");
    // a room without a number: its name alone
    assert_eq!(tag_text(&format!("MECH{TAG_SEP}"), PdfTextMode::Base14Ascii), "MECH");
    assert_eq!(tag_text(&format!("{TAG_SEP}"), PdfTextMode::Base14Ascii), "-");
}

/// A pipe 500 mm outside the room (within the 1,000 mm the detail shows round it) on 2F
/// only: 2F is a sheet of its own (reviewer mutant 951, the round left out).
#[test]
fn fix3_detail_compares_the_round_of_the_room() {
    let mut p = Project::blank();
    p.levels = (0..3).map(|i| Level { name: format!("{}F", i + 1), elev: 4000.0 * i as f32, height: 4000.0 }).collect();
    for l in 0..3 {
        p.add(l, Kind::Room { a: p2(1000.0, 1000.0), b: p2(9000.0, 7000.0), name: "MECH".into(), num: String::new() });
        p.add(l, Kind::Wall { a: p2(1000.0, 7000.0), b: p2(9000.0, 7000.0), t: 200.0, h: 3600.0, wt: WallType::Int200 });
        p.add(l, Kind::Equip { p: p2(4000.0, 4000.0), w: 2000.0, d: 1000.0, h: 1800.0, rot: 0.0, et: EquipType::Ahu, name: "AHU-1".into() });
    }
    p.add(1, Kind::Pipe { a: p2(2000.0, 7500.0), b: p2(8000.0, 7500.0), dia: 80.0, z: 2600.0, sys: PipeSys::HwSupply });
    let t: Vec<String> = export_pdf(&p, &ascii()).sheets.iter().filter(|s| matches!(s.kind, SheetKind::MechDetail { .. })).map(|s| s.title.clone()).collect();
    assert_eq!(t, vec!["MECH DETAIL: MECH 1F, 3F SAME".to_string(), "MECH DETAIL: MECH 2F".to_string()]);
}

/// The natural order: digits by their value, the rest as text.
#[test]
fn fix3_natural_key_orders_numbers_by_value() {
    let mut v = vec!["FCU-1-10", "fcu-1-2", "FCU-1-1", "FCU-10", "FCU-9", "AHU"];
    v.sort_by_key(|s| natural_key(s));
    assert_eq!(v, vec!["AHU", "FCU-1-1", "fcu-1-2", "FCU-1-10", "FCU-9", "FCU-10"]);
}

/// 18 BWO marks 1,200 mm apart, 25 marks 150 mm apart and 6 pairs on one spot: every number with no leader is
/// nearer its own mark than any other, every leader is at least 1.5 pt and starts at its
/// own mark, and no text nor white back covers a mark's circle.
#[test]
fn fix3_bwo_number_reads_as_its_own_mark() {
    let mut p = Project::blank();
    p.levels = vec![Level { name: "1F".into(), elev: 0.0, height: 4000.0 }];
    p.add(0, Kind::Room { a: p2(0.0, 0.0), b: p2(9000.0, 6000.0), name: "MECH".into(), num: String::new() });
    p.add(0, Kind::Duct { a: p2(500.0, 3000.0), b: p2(8500.0, 3000.0), w: 400.0, h: 300.0, z: 2800.0, sys: DuctSys::Supply });
    let mut marks: Vec<(f64, f64)> = Vec::new();
    for i in 0..6 {
        for j in 0..3 {
            marks.push((1500.0 + 1200.0 * i as f64, 1500.0 + 1200.0 * j as f64));
        }
    }
    for i in 0..5 {
        for j in 0..5 {
            marks.push((6000.0 + 150.0 * i as f64, 4000.0 + 150.0 * j as f64));
        }
    }
    for k in 0..6 {
        marks.push((1000.0 + 300.0 * k as f64, 5500.0));
        marks.push((1000.0 + 300.0 * k as f64, 5500.0));
    }
    for m in &marks {
        p.add(0, Kind::Text { p: p2(m.0 as f32, m.1 as f32), s: "BWO-D 300x300".into(), size: 2.5 });
    }
    let out = export_pdf(&p, &ascii());
    let plan = &page_streams(&out.bytes)[0];
    // the circles (r 1.6) and the purple 0.3 pt leaders, in order
    let mut circles: Vec<(f64, f64)> = Vec::new();
    let mut leaders: Vec<[f64; 4]> = Vec::new();
    let mut backs: Vec<[f64; 4]> = Vec::new();
    let (mut purple, mut thin, mut white) = (false, false, false);
    for l in plan.lines() {
        let v: Vec<&str> = l.split_whitespace().collect();
        let num = |k: usize| v[k].parse::<f64>().unwrap();
        match v.last().copied() {
            Some("RG") => purple = l == "0.550 0.100 0.450 RG",
            Some("rg") => white = l == "1.000 1.000 1.000 rg",
            Some("w") => thin = l == "0.30 w",
            Some("S") if v.len() == 7 && v[2] == "m" && purple && thin => leaders.push([num(0), num(1), num(3), num(4)]),
            Some("S") if v.len() > 9 && v[2] == "m" && v[9] == "c" && (num(8) - num(1) - 1.6).abs() < 0.02 => circles.push((num(7), num(1))),
            Some("f") if v.len() == 5 && v[4] == "f" && white => backs.push([num(0), num(1), num(0) + num(2), num(1) + num(3)]),
            _ => {}
        }
    }
    assert_eq!(circles.len(), marks.len());
    // model to sheet: from the outermost marks
    let (mx0, mx1) = (marks.iter().map(|m| m.0).fold(f64::MAX, f64::min), marks.iter().map(|m| m.0).fold(f64::MIN, f64::max));
    let (cx0, cx1) = (circles.iter().map(|c| c.0).fold(f64::MAX, f64::min), circles.iter().map(|c| c.0).fold(f64::MIN, f64::max));
    let k = (cx1 - cx0) / (mx1 - mx0);
    let (my0, cy0) = (marks.iter().map(|m| m.1).fold(f64::MAX, f64::min), circles.iter().map(|c| c.1).fold(f64::MAX, f64::min));
    let at = |m: (f64, f64)| (cx0 + k * (m.0 - mx0), cy0 + k * (m.1 - my0));
    let dist = |b: &[f64; 4], c: (f64, f64)| ((b[0] - c.0).max(0.0).max(c.0 - b[2])).hypot((b[1] - c.1).max(0.0).max(c.1 - b[3]));
    let (mut near, mut led) = (0, 0);
    for (_, size, x, y, t) in tj(plan) {
        let b = [x, y - 0.22 * size, x + text_w(&t, size, "F1", PdfTextMode::Base14Ascii), y + 0.78 * size];
        for c in &circles {
            let r = [c.0 - 1.6, c.1 - 1.6, c.0 + 1.6, c.1 + 1.6];
            assert!(!(b[0] < r[2] && r[0] < b[2] && b[1] < r[3] && r[1] < b[3]), "'{t}' over the mark at {c:?}");
        }
        let Some(n) = t.strip_prefix('B').and_then(|n| n.parse::<usize>().ok()) else { continue };
        let own = at(marks[n - 1]);
        let end = leaders.iter().find(|l| [(l[2], l[3]), (l[0], l[1])].iter().any(|e| e.0 >= b[0] - 0.6 && e.0 <= b[2] + 0.6 && e.1 >= b[1] - 0.6 && e.1 <= b[3] + 0.6));
        match end {
            Some(l) => {
                led += 1;
                assert!((l[2] - l[0]).hypot(l[3] - l[1]) >= 1.5 - 0.02, "B{n}: leader {l:?}");
                assert!((l[0] - own.0).hypot(l[1] - own.1) < 1.6 + 0.05, "B{n}: leader {l:?} not from its mark {own:?}");
            }
            None => {
                near += 1;
                let d = dist(&b, own);
                for (j, m) in marks.iter().enumerate() {
                    if j != n - 1 {
                        assert!(dist(&b, at(*m)) > d + 0.4, "B{n} at {d:.2} pt, B{} at {:.2} pt", j + 1, dist(&b, at(*m)));
                    }
                }
            }
        }
    }
    assert!(near >= 18 && led >= 12, "{near} near, {led} led");
    for w in &backs {
        for c in &circles {
            assert!(!(w[0] < c.0 + 1.6 && c.0 - 1.6 < w[2] && w[1] < c.1 + 1.6 && c.1 - 1.6 < w[3]), "a white back {w:?} over the mark at {c:?}");
        }
    }
}

/// The seams of two faces of different slopes sit on one grid: every seam of the
/// shallower is a seam of the steeper, and each strip changes depth by at most 100 mm.
#[test]
fn fix3_strip_seams_on_a_shared_grid() {
    let a = strip_seams(0.0, 10_000.0, 1000.0);
    let b = strip_seams(3100.0, 9000.0, 2400.0);
    assert!(a.len() >= 9 && b.len() >= 23, "{} {}", a.len(), b.len());
    for s in a.iter().filter(|s| **s > 3000.0 && **s < 9000.0) {
        assert!(s <= &3100.0 || b.iter().any(|t| (t - s).abs() < 1e-6), "{s} not in {b:?}");
    }
    for (seams, u0, u1, d) in [(&a, 0.0, 10_000.0, 1000.0), (&b, 3100.0, 9000.0, 2400.0)] {
        let cuts: Vec<f64> = std::iter::once(u0).chain(seams.iter().copied()).chain(std::iter::once(u1)).collect();
        assert!(cuts.windows(2).all(|w| (w[1] - w[0]) * d / (u1 - u0) <= STRIP_DEPTH + 1e-6 && w[1] > w[0]), "{cuts:?}");
        assert!(seams.iter().all(|s| (s / 25.0 * 16.0).fract().abs() < 1e-9), "{seams:?}");
    }
    // steeper than the finest grid: equal strips
    let c = strip_seams(0.0, 10.0, 5000.0);
    assert_eq!(c.len(), 49);
}
