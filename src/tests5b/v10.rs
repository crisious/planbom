//! 5B-2 V10: one sheet list for every way out, tables that go on, the model's risers,
//! spools `m of n`, one text function and labels that do not overlap. Expected values
//! are worked by hand in the comments.
use super::*;
use crate::model::{EquipType, Level, WallType};
use serde_json::json;

/// The content streams of a PDF, page by page.
pub(crate) fn page_streams(pdf: &[u8]) -> Vec<String> {
    let s = String::from_utf8_lossy(pdf);
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(i) = s[at..].find(">>\nstream\n") {
        let start = at + i + ">>\nstream\n".len();
        let end = start + s[start..].find("endstream").unwrap();
        out.push(s[start..end].to_string());
        at = end;
    }
    out
}

/// (font, size, x, y, text) of every `Tj` of a stream.
pub(crate) fn tj(stream: &str) -> Vec<(String, f64, f64, f64, String)> {
    let mut out = Vec::new();
    for l in stream.lines() {
        let Some(rest) = l.strip_prefix("BT /") else { continue };
        let Some(i) = rest.find(" Td (") else { continue };
        let head: Vec<&str> = rest[..i].split_whitespace().collect();
        let Some(t) = rest[i + 5..].strip_suffix(") Tj ET") else { continue };
        let num = |k: usize| head[k].parse::<f64>().unwrap();
        out.push((head[0].to_string(), num(1), num(3), num(4), t.replace("\\(", "(").replace("\\)", ")").replace("\\\\", "\\")));
    }
    out
}

/// Pairs of `Tj` texts of a stream whose boxes overlap (the placer's boxes).
pub(crate) fn overlaps(stream: &str) -> usize {
    let b: Vec<[f64; 4]> = tj(stream)
        .iter()
        .map(|(f, size, x, y, t)| LabelPlacer::text_box(*x, *y, text_w(t, *size, f, PdfTextMode::Base14Ascii), *size))
        .collect();
    let mut n = 0;
    for i in 0..b.len() {
        for j in i + 1..b.len() {
            let (p, q) = (b[i], b[j]);
            if p[0] < q[2] - 0.01 && q[0] < p[2] - 0.01 && p[1] < q[3] - 0.01 && q[1] < p[3] - 0.01 {
                n += 1;
            }
        }
    }
    n
}

fn ascii() -> PdfPlotExtOptions {
    PdfPlotExtOptions { text_mode: PdfTextMode::Base14Ascii, ..Default::default() }
}

fn fire_riser(p: &mut Project, levels: Vec<usize>, dn: Vec<f32>) {
    crate::mepeng::create_riser_stubs(p, &crate::mepeng::RiserSpec {
        kind: crate::mepeng::RiserKind::Pipe(PipeSys::Fire),
        x: 500.0,
        y: 500.0,
        z_by_level: levels.iter().map(|_| 2800.0).collect(),
        size_by_level: dn.iter().map(|&d| (d, d)).collect(),
        dir: p2(1.0, 0.0),
        levels,
        tag: vec![],
    });
}

fn three_levels() -> Project {
    let mut p = Project::blank();
    p.levels.push(Level { name: "3F".into(), elev: 8000.0, height: 4000.0 });
    p
}

/// V10 test 24: a fire riser 1F-3F, DN150 / 150 / 100, made by `create_riser_stubs`.
/// The three stubs share (system, x, y), so they are one column: DN150 twice, DN100
/// once, and none of the old made-up trunks.
#[test]
fn v10_riser_diagram_draws_the_model_risers() {
    let mut p = three_levels();
    fire_riser(&mut p, vec![0, 1, 2], vec![150.0, 150.0, 100.0]);
    let cols = riser_columns(&p);
    assert_eq!(cols.len(), 1, "{cols:?}");
    assert_eq!(cols[0].sizes, vec![(0, "DN150".to_string()), (1, "DN150".to_string()), (2, "DN100".to_string())]);
    let out = export_pdf(&p, &ascii());
    let i = out.sheets.iter().position(|s| matches!(s.kind, SheetKind::Riser { .. })).unwrap();
    let st = &page_streams(&out.bytes)[i];
    let texts: Vec<String> = tj(st).into_iter().map(|t| t.4).collect();
    assert_eq!(texts.iter().filter(|t| *t == "DN150").count(), 2, "{texts:?}");
    assert_eq!(texts.iter().filter(|t| *t == "DN100").count(), 1);
    assert_eq!(texts.iter().filter(|t| *t == "FP PIPE").count(), 1);
    for gone in ["SA DUCT", "RA DUCT", "HWS PIPE", "CW PIPE"] {
        assert!(!texts.iter().any(|t| t == gone), "{gone}");
    }
    // joined 1F-2F and 2F-3F: the two lines of width 2 of the column
    let x = frame_viewport(1190.55, 841.89).0 + 90.0 + 0.5 * RISER_COL_W;
    let joins = st.lines().filter(|l| l.starts_with(&format!("{x:.2} ")) && l.ends_with(" l S") && l.matches(&format!("{x:.2}")).count() == 2).count();
    assert_eq!(joins, 2, "{st}");

    // 1F and 3F only: the stubs are not next to each other, so nothing joins them
    let mut gap = three_levels();
    fire_riser(&mut gap, vec![0, 2], vec![150.0, 100.0]);
    assert_eq!(riser_columns(&gap)[0].sizes.len(), 2);
    let out = export_pdf(&gap, &ascii());
    let i = out.sheets.iter().position(|s| matches!(s.kind, SheetKind::Riser { .. })).unwrap();
    let st = &page_streams(&out.bytes)[i];
    // 5B-2 fix later-5: half a storey from each stub toward the gap, so exactly one
    // storey height (two halves) stands empty over 2F and no line crosses it
    let segs: Vec<(f64, f64)> = st
        .lines()
        .filter(|l| l.starts_with(&format!("{x:.2} ")) && l.ends_with(" l S") && l.matches(&format!("{x:.2}")).count() == 2)
        .map(|l| {
            let v: Vec<f64> = l.split_whitespace().filter_map(|t| t.parse().ok()).collect();
            (v[1].min(v[3]), v[1].max(v[3]))
        })
        .collect();
    assert_eq!(segs.len(), 2, "two half lines: {st}");
    let (lo, hi) = if segs[0].0 < segs[1].0 { (segs[0], segs[1]) } else { (segs[1], segs[0]) };
    let half = lo.1 - lo.0;
    assert!(half > 1.0 && (hi.1 - hi.0 - half).abs() < 0.02, "{segs:?}");
    assert!((hi.0 - lo.1 - 2.0 * half).abs() < 0.02, "one storey empty, no more: {segs:?}");

    // no riser, no riser sheet
    let none = three_levels();
    assert!(!plan_sheets(&none, &ascii()).iter().any(|s| matches!(s.kind, SheetKind::Riser { .. })));
}

/// V10: the system comes from the element, not the note's words.
#[test]
fn v10_riser_system_is_the_element_kind() {
    let mut p = three_levels();
    fire_riser(&mut p, vec![0, 1], vec![100.0, 100.0]);
    for e in p.elements.iter_mut() {
        e.note = e.note.replace("FP", "SA DUCT");
    }
    let cols = riser_columns(&p);
    assert_eq!(cols.len(), 1);
    assert_eq!(class_code(cols[0].class), "FP PIPE");
}

/// V10 test 25 (the quantity table): 45 rows go on two sheets. The rows a sheet holds:
/// the first row's top is 34 pt below the viewport top (795.04 pt on A3) and the last
/// must end 8 pt above its bottom (143.23 pt): (795.04 - 34 - 151.23) / 16 = 38.1, so
/// 38 rows, then 7.
#[test]
fn v10_quantity_table_goes_on() {
    let mut p = Project::blank();
    for i in 0..45 {
        p.add(0, Kind::Duct { a: p2(0.0, i as f32 * 1000.0), b: p2(5000.0, i as f32 * 1000.0), w: 100.0 + 10.0 * i as f32, h: 200.0, z: 2800.0, sys: DuctSys::Supply });
    }
    assert_eq!(table_room(841.89), 38);
    let opts = PdfPlotExtOptions { text_mode: PdfTextMode::Base14Ascii, ..PdfPlotExtOptions::from_config(&PdfPlotConfig::default()) };
    let out = export_pdf(&p, &opts);
    let kinds: Vec<&SheetKind> = out.sheets.iter().map(|s| &s.kind).collect();
    assert_eq!(kinds, [&SheetKind::Plan { level: 0 }, &SheetKind::Plan { level: 1 }, &SheetKind::Schedule { page: 0, pages: 2 }, &SheetKind::Schedule { page: 1, pages: 2 }]);
    assert_eq!(count_pdf_pages(&out.bytes), 4);
    let pages = page_streams(&out.bytes);
    let rows = |k: usize| tj(&pages[k]).iter().filter(|t| t.4 == "DUCT").count();
    assert_eq!((rows(2), rows(3)), (38, 7));
    let all = |k: usize| tj(&pages[k]).into_iter().map(|t| t.4).collect::<Vec<_>>();
    assert!(all(2).contains(&"CATEGORY (1/2)".to_string()) && all(3).contains(&"CATEGORY (2/2)".to_string()));
    assert!(all(2).contains(&"SCHEDULE & LEGEND (1/2)".to_string()));
    assert!(all(2).contains(&"CONTINUED ON NEXT SHEET (2/2)".to_string()));
    assert!(all(3).contains(&"SHEET 04/04".to_string()));
    // the legend is on the first sheet only
    assert!(all(2).contains(&"LEGEND / SYMBOLS".to_string()) && !all(3).contains(&"LEGEND / SYMBOLS".to_string()));
}

/// V10: every way out has the same sheets, and the count is the list's length. The
/// sample with a fire riser: 2 plans + 1 riser + 1 table + 2 sections + 1 detail + 1
/// spool sheet (the two ducts and the pipe; the 200 mm riser stubs are left out) + 1 SLD
/// (the FCU's virtual panel) = 9.
#[test]
fn v10_every_way_out_counts_the_sheet_list() {
    let mut p = Project::blank();
    p.add(0, Kind::Wall { a: p2(0.0, 0.0), b: p2(10_000.0, 0.0), t: 300.0, h: 3600.0, wt: WallType::Ext300 });
    p.add(0, Kind::Duct { a: p2(1000.0, 3000.0), b: p2(9000.0, 3000.0), w: 400.0, h: 300.0, z: 2800.0, sys: DuctSys::Supply });
    p.add(0, Kind::Pipe { a: p2(1000.0, 5000.0), b: p2(9000.0, 5000.0), dia: 50.0, z: 2600.0, sys: PipeSys::HwSupply });
    p.add(0, Kind::Equip { p: p2(1500.0, 1500.0), w: 1200.0, d: 600.0, h: 300.0, rot: 0.0, et: EquipType::Fcu, name: "FCU-1".into() });
    p.add(1, Kind::Duct { a: p2(1000.0, 3000.0), b: p2(8000.0, 3000.0), w: 350.0, h: 250.0, z: 2800.0, sys: DuctSys::Return });
    fire_riser(&mut p, vec![0, 1], vec![100.0, 100.0]);
    let opts = PdfPlotExtOptions::default();
    let list = plan_sheets(&p, &opts);
    assert_eq!(list.len(), 9, "{list:?}");
    assert_eq!(count_pdf_pages(&export_project_pdf_ext(&p, &opts)), 9);
    let mut srv = crate::mcp::McpServer::new(p.clone());
    let got = srv.call_tool("export_pdf_plot", &json!({})).unwrap();
    assert_eq!(got["pages"], 9);
    assert_eq!(got["sheets"].as_array().unwrap().len(), 9);
    let no_sld = srv.call_tool("export_pdf_plot", &json!({ "include_sld": false })).unwrap();
    assert_eq!(no_sld["pages"], 8);
    let bad = srv.call_tool("export_pdf_plot", &json!({ "include_sdl": false })).unwrap_err();
    assert!(bad.1.contains("include_sdl"), "{bad:?}");
    let ps = crate::planscript::preview_script(&p, 0, "PDFPLOT");
    assert_eq!(ps.err_count, 0, "{:?}", ps.outcomes);
    let msg = format!("{:?}", ps.outcomes);
    assert!(msg.contains("PDFPLOT generated 9 pages"), "{msg}");
    let ps = crate::planscript::preview_script(&p, 0, "PDFPLOT sld=false");
    assert!(format!("{:?}", ps.outcomes).contains("PDFPLOT generated 8 pages"));
}

/// V10: `max_spool_sheets` 1 holds 4 of the 6 spools: one of each (system, size)
/// first. Six pipes (HWS 50 three times, HWS 80, CW 25, FP 100) and a 200 mm fire riser
/// stub, which is not a spool sheet's business.
#[test]
fn v10_spools_m_of_n() {
    let mut p = Project::blank();
    for (i, (dia, sys)) in [(50.0, PipeSys::HwSupply), (50.0, PipeSys::HwSupply), (50.0, PipeSys::HwSupply), (80.0, PipeSys::HwSupply), (25.0, PipeSys::ColdWater), (100.0, PipeSys::Fire)].into_iter().enumerate() {
        p.add(0, Kind::Pipe { a: p2(0.0, i as f32 * 2000.0), b: p2(4000.0, i as f32 * 2000.0), dia, z: 2600.0, sys });
    }
    fire_riser(&mut p, vec![0], vec![100.0]);
    let opts = PdfPlotExtOptions { max_spool_sheets: 1, include_sld: false, ..ascii() };
    let out = export_pdf(&p, &opts);
    assert_eq!(out.sheets.iter().filter(|s| matches!(s.kind, SheetKind::Spool { .. })).count(), 1);
    assert!(out.notes.iter().any(|n| n.contains("스풀 6개 중 4개")), "{:?}", out.notes);
    let i = out.sheets.iter().position(|s| matches!(s.kind, SheetKind::Spool { .. })).unwrap();
    let texts: Vec<String> = tj(&page_streams(&out.bytes)[i]).into_iter().map(|t| t.4).collect();
    assert!(texts.iter().any(|t| t.starts_with("4 OF 6 SPOOLS")), "{texts:?}");
    // the four on the sheet are the four different (system, size)
    let plan = sheet_plan(&p, &opts);
    let mut keys: Vec<(String, String)> = plan.spools.iter().map(|v| (v.system_label.clone(), v.segments[0].size_label.clone())).collect();
    keys.dedup();
    assert_eq!(keys.len(), 4, "{keys:?}");
    // all six fit on two sheets: nothing to say
    let all = export_pdf(&p, &PdfPlotExtOptions { max_spool_sheets: 2, ..opts });
    assert!(all.notes.iter().all(|n| !n.contains("스풀")));
}

/// V10 test 27: Korean names stay. Level `지하1층`, panel `분전반-가`, note `점검구`:
/// in the outline mode the plan draws them as glyph outlines (4 + 5 + 3 = 12 glyphs at
/// least, the title block and banner add more) and never the fallbacks; the ASCII mode
/// keeps the old fallbacks.
#[test]
fn v10_korean_names_stay() {
    let mut p = Project::blank();
    p.levels.truncate(1);
    p.levels[0].name = "지하1층".into();
    p.add(0, Kind::Panel { p: p2(2000.0, 2000.0), w: 800.0, d: 300.0, h: 1800.0, rot: 0.0, name: "분전반-가".into() });
    p.add(0, Kind::Text { p: p2(6000.0, 2000.0), s: "점검구".into(), size: 2.5 });
    p.add(0, Kind::Wall { a: p2(0.0, 0.0), b: p2(10_000.0, 0.0), t: 200.0, h: 3000.0, wt: WallType::Ext300 });
    let outline = PdfPlotExtOptions { include_sld: false, include_spool_iso: false, ..Default::default() };
    let st = &page_streams(&export_project_pdf_ext(&p, &outline))[0];
    let fills = st.lines().filter(|l| *l == "f").count();
    let glyphs = |t: &str| t.chars().filter(|c| *c != ' ').count();
    // title block "PLAN: 지하1층 (FL+0)", banner "기계설비 시공도 - 지하1층 평면도", panel, note
    let least = glyphs("PLAN: 지하1층 (FL+0)") + glyphs("기계설비 시공도 - 지하1층 평면도") + glyphs("분전반-가") + glyphs("점검구");
    assert!(fills >= least, "{fills} fills, {least} glyphs");
    let texts: Vec<String> = tj(st).into_iter().map(|t| t.4).collect();
    for fallback in ["PNL", "LEVEL 1", "TEXT", "FL"] {
        assert!(!texts.iter().any(|t| t == fallback), "{fallback}: {texts:?}");
    }
    let st = &page_streams(&export_project_pdf_ext(&p, &PdfPlotExtOptions { text_mode: PdfTextMode::Base14Ascii, ..outline }))[0];
    let texts: Vec<String> = tj(st).into_iter().map(|t| t.4).collect();
    // the old ASCII rule: what is left of `지하1층` is `1`; nothing of `분전반-가` is;
    // a name that lost its Hangul says so (w6b review later-7), and the note `점검구`
    // leaves the mark alone rather than nothing
    assert!(texts.contains(&"PNL(KR)".to_string()) && texts.contains(&"PLAN: 1(KR) (FL+0)".to_string()), "{texts:?}");
    assert!(texts.contains(&"(KR)".to_string()), "{texts:?}");
    assert_eq!(st.lines().filter(|l| *l == "f").count(), 0);
}

/// `put_text` draws one outline for each glyph of a non-ASCII text, and a Base-14 text
/// for ASCII.
#[test]
fn v10_one_text_function() {
    let mut s = PdfStream::new();
    put_text(&mut s, 10.0, 10.0, 8.0, "F2", "분전반-가 1", PdfTextMode::VectorHangulOutline);
    assert_eq!(s.buf.lines().filter(|l| *l == "f").count(), 6, "분 전 반 - 가 1: 6 glyphs, the space is a gap");
    assert!(!s.buf.contains(" Tj "));
    let mut s = PdfStream::new();
    put_text(&mut s, 10.0, 10.0, 8.0, "F2", "EP-1", PdfTextMode::VectorHangulOutline);
    assert_eq!(s.buf, "BT /F2 8.0 Tf 10.00 10.00 Td (EP-1) Tj ET\n");
    // Helvetica "EP-1": E 667 + P 667 + - 333 + 1 556 = 2223 / 1000 x 10 pt
    assert!((text_w("EP-1", 10.0, "F1", PdfTextMode::Base14Ascii) - 22.23).abs() < 1e-9);
    assert!((text_w("EP-1", 10.0, "F2", PdfTextMode::Base14Ascii) - 24.0).abs() < 1e-9);
}

/// V10 test 26 on a dense plan: twelve parallel ducts 300 mm apart with the same size
/// each get their label only where it is clear, the rest are counted and written as
/// omitted, and no two texts overlap. Labels + left out = the labels wanted.
#[test]
fn v10_labels_do_not_overlap() {
    let mut p = Project::blank();
    p.levels.truncate(1);
    for i in 0..12 {
        let y = i as f32 * 300.0;
        p.add(0, Kind::Duct { a: p2(0.0, y), b: p2(6000.0, y), w: 200.0, h: 150.0 + i as f32, z: 2800.0, sys: DuctSys::Supply });
        p.add(0, Kind::Pipe { a: p2(0.0, y + 100.0), b: p2(6000.0, y + 100.0), dia: 20.0 + i as f32, z: 2600.0, sys: PipeSys::ColdWater });
    }
    let (s, n) = plan_of(&p);
    assert_eq!(n.placed + n.skipped, 24, "{n:?}");
    assert_eq!(overlaps(&s), 0);
    if n.skipped > 0 {
        assert!(tj(&s).iter().any(|t| t.4 == format!("{} LABELS OMITTED (NO CLEAR PLACE)", n.skipped)));
    }
    // twenty pipes of twenty sizes on one line: six places for all of them, so at least
    // fourteen are left out, and the sheet says how many
    let mut q = Project::blank();
    q.levels.truncate(1);
    for i in 0..20 {
        q.add(0, Kind::Pipe { a: p2(0.0, 0.0), b: p2(6000.0, 0.0), dia: 20.0 + i as f32, z: 2600.0, sys: PipeSys::ColdWater });
    }
    let (s, n) = plan_of(&q);
    assert!(n.skipped >= 14 && n.placed + n.skipped == 20, "{n:?}");
    assert!(tj(&s).iter().any(|t| t.4 == format!("{} LABELS OMITTED (NO CLEAR PLACE)", n.skipped)), "{n:?}");
    assert_eq!(overlaps(&s), 0);
}

/// V10: a run of one size drawn in three pieces gets one label.
#[test]
fn v10_one_label_for_a_run() {
    let mut p = Project::blank();
    p.levels.truncate(1);
    for (a, b) in [(0.0, 3000.0), (3000.0, 7000.0), (7000.0, 9000.0)] {
        p.add(0, Kind::Pipe { a: p2(a, 0.0), b: p2(b, 0.0), dia: 50.0, z: 2600.0, sys: PipeSys::HwSupply });
    }
    // a different size after it is its own label
    p.add(0, Kind::Pipe { a: p2(9000.0, 0.0), b: p2(12000.0, 0.0), dia: 40.0, z: 2600.0, sys: PipeSys::HwSupply });
    let (s, _) = plan_of(&p);
    let texts: Vec<String> = tj(&s).into_iter().map(|t| t.4).collect();
    assert_eq!(texts.iter().filter(|t| t.starts_with("HWS DN50")).count(), 1, "{texts:?}");
    assert_eq!(texts.iter().filter(|t| t.starts_with("HWS DN40")).count(), 1);
}

/// The first plan sheet of `p` (ASCII mode, A3) and its label count.
fn plan_of(p: &Project) -> (String, LabelCount) {
    let (pw, ph) = PaperSize::A3Landscape.size_pt();
    let mut s = PdfStream::new();
    let opts = PdfPlotExtOptions { paper: Some(PaperSize::A3Landscape), text_mode: PdfTextMode::Base14Ascii, ..Default::default() };
    let view = sheet_plan(p, &opts).plan_view;
    let n = draw_plan_sheet(&mut s, p, &PdfPlotConfig::default(), &BTreeMap::new(), &view, None, 0, "1F", 0.0, 1, 1, pw, ph, PdfTextMode::Base14Ascii);
    (s.buf, n.count)
}

/// V10: BWO markers show their number on the plan and are listed on the table sheet.
#[test]
fn v10_bwo_numbers_and_list() {
    // Numbers go by (text, level height, model order) so each kind of opening is one
    // run of numbers and the list is one row a kind: by hand D 600x400 = B1, the three
    // P DN250 = B2 (1F, first), B3 (1F, second), B4 (2F).
    let mut p = Project::blank();
    p.levels[0].name = "1F".into();
    p.levels[1].name = "2F".into();
    p.add(1, Kind::Text { p: p2(1000.0, 1000.0), s: "BWO-P DN250".into(), size: 2.5 });
    p.add(0, Kind::Text { p: p2(1000.0, 1000.0), s: "BWO-P DN250".into(), size: 2.5 });
    p.add(0, Kind::Text { p: p2(3000.0, 1000.0), s: "BWO-D 600x400".into(), size: 2.5 });
    p.add(0, Kind::Text { p: p2(5000.0, 1000.0), s: "BWO 손으로 쓴 메모".into(), size: 2.5 });
    p.add(0, Kind::Text { p: p2(7000.0, 1000.0), s: "BWO-P DN250".into(), size: 2.5 });
    let opts = PdfPlotExtOptions { text_mode: PdfTextMode::Base14Ascii, ..PdfPlotExtOptions::from_config(&PdfPlotConfig::default()) };
    let out = export_pdf(&p, &opts);
    let pages = page_streams(&out.bytes);
    let plan: Vec<String> = tj(&pages[0]).into_iter().map(|t| t.4).collect();
    for b in ["B1", "B2", "B3"] {
        assert!(plan.contains(&b.to_string()), "{b} {plan:?}");
    }
    assert!(!plan.contains(&"B4".to_string()), "B4 is on 2F: {plan:?}");
    let plan2: Vec<String> = tj(&pages[1]).into_iter().map(|t| t.4).collect();
    assert!(plan2.contains(&"B4".to_string()), "{plan2:?}");
    assert!(!plan.iter().any(|t| t.starts_with("BWO-")), "{plan:?}");
    assert!(plan.iter().any(|t| t.starts_with("BWO")), "a handwritten note stays: {plan:?}");
    let table: Vec<String> = tj(&pages[2]).into_iter().map(|t| t.4).collect();
    assert!(table.contains(&"BWO B1".to_string()) && table.contains(&"BWO-D 600x400 (1F)".to_string()), "{table:?}");
    assert!(table.contains(&"BWO B2-B4".to_string()) && table.contains(&"BWO-P DN250 (1F-2F, 2 LEVELS)".to_string()), "{table:?}");
    let rows = schedule_rows(&p, &bwo_numbers(&p));
    let bwo_rows: Vec<&[String; 4]> = rows.iter().filter(|r| r[0].starts_with("BWO B")).collect();
    assert_eq!(bwo_rows.len(), 2, "one row a kind of opening: {bwo_rows:?}");
    assert_eq!(bwo_rows[1][2], "3");
}
