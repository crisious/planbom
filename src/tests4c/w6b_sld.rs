//! 4C W6b: the SLD conditions of the W5/W6 review. Panel names as they are in the
//! Hangul mode and distinct in the ASCII mode; Hangul-mode widths from the font; `*`
//! only after assumed values; footnotes only for the marks on the sheet; the review's
//! mutants 101, 108, 110, 111 and 114. Expected values are worked by hand.
use super::*;
use crate::kecpanel::{evaluate_kec_project, KecProjectReport};
use crate::model::{p2, EquipType, Kind, Project};
use serde_json::json;

const ASCII: PdfTextMode = PdfTextMode::Base14Ascii;
const HANGUL: PdfTextMode = PdfTextMode::VectorHangulOutline;

/// `panels` (name, FCUs with `note`) 20 m apart on level 0 `1F` (and 1 m apart beside).
fn build(panels: &[(&str, usize, &str)]) -> (Project, Vec<u64>) {
    let mut p = Project::blank();
    p.levels.truncate(1);
    p.levels[0].name = "1F".into();
    let mut ids = Vec::new();
    for (i, (name, n, note)) in panels.iter().enumerate() {
        let x = i as f32 * 20_000.0;
        ids.push(p.add(0, Kind::Panel { p: p2(x, 0.0), w: 800.0, d: 300.0, h: 1800.0, rot: 0.0, name: name.to_string() }));
        for j in 0..*n {
            let id = p.add(0, Kind::Equip { p: p2(x + 1_000.0, 1_000.0 + j as f32 * 300.0), w: 600.0, d: 400.0, h: 250.0, rot: 0.0, et: EquipType::Fcu, name: format!("FCU-{}-{}", i + 1, j + 1) });
            let k = p.index_of(id).unwrap();
            p.elements[k].note = note.to_string();
        }
    }
    (p, ids)
}

fn record(p: &mut Project, kv: serde_json::Value) {
    let row: crate::runtable::Row = serde_json::from_value(json!({ "level": 0 })).unwrap();
    p.run_table.rows.push(row);
    for (k, v) in kv.as_object().unwrap() {
        p.run_table.rows[0].engineering.0.insert(k.clone(), v.clone());
    }
}

fn a3() -> (PdfPlotConfig, f64, f64) {
    let cfg = PdfPlotConfig { paper: PaperSize::A3Landscape, ..Default::default() };
    let (pw, ph) = cfg.paper.size_pt();
    (cfg, pw, ph)
}

/// (report, pages, sheet bodies)
fn sheets(p: &Project, mode: PdfTextMode) -> (KecProjectReport, Vec<SldPage>, Vec<String>) {
    let r = evaluate_kec_project(p, None);
    let (cfg, pw, ph) = a3();
    let pages = sld_pages(&r, sld_bus_w(pw), mode);
    let opts = PdfPlotExtOptions { text_mode: mode, ..Default::default() };
    let bodies = pages
        .iter()
        .map(|pg| {
            let mut st = PdfStream::new();
            draw_sld_sheet(&mut st, &cfg, &opts, &r, pg, pg.index + 1, pages.len(), pw, ph);
            String::from_utf8(st.finish()).unwrap()
        })
        .collect();
    (r, pages, bodies)
}

/// The Courier / Helvetica text runs of a sheet body.
fn runs(body: &str) -> Vec<String> {
    body.lines()
        .filter_map(|l| l.strip_prefix("BT /"))
        .filter_map(|l| l.split_once(" Td (").map(|(_, t)| t.strip_suffix(") Tj ET").unwrap_or(t).replace("\\(", "(").replace("\\)", ")").replace("\\\\", "\\")))
        .collect()
}

/// The right end of the ink of `text` drawn by `draw_hangul_text` at x 0: the largest x
/// of its outline points (curve control points bound the curve).
fn ink_right(text: &str, size: f64) -> f64 {
    let mut s = PdfStream::new();
    draw_hangul_text(&mut s, 0.0, 0.0, size, text, HANGUL);
    let body = String::from_utf8(s.finish()).unwrap();
    let mut right = 0.0f64;
    for l in body.lines() {
        let f: Vec<&str> = l.split_whitespace().collect();
        if matches!(f.last(), Some(&"m") | Some(&"l") | Some(&"c")) {
            for x in f[..f.len() - 1].iter().step_by(2) {
                right = right.max(x.parse::<f64>().unwrap());
            }
        }
    }
    right
}

/// W6b-4 (review later-1, mutant 101): in the Hangul mode a text that is not all ASCII
/// is drawn in NanumGothic outlines, every letter; its measured width must hold its ink
/// (the upper-case `W` is wider than Courier's 0.6 em, Hangul is not 0.5 em) and not be
/// more than one em wider.
#[test]
fn w6b_hangul_mode_width_holds_the_ink() {
    for text in ["MWMWMWMWMWMWMWMWMWMW-MAIN (1F) (계속)", "전등분전반-동관-1 (1F)", "공조기 지하주차장 급기팬 2-1", "EMERGENCY-GENERATOR-PANEL-NORTH (계속)"] {
        for size in [5.0, 7.0] {
            let (w, ink) = (sld_text_w(text, size, HANGUL), ink_right(text, size));
            assert!(ink <= w + 0.02 && w - ink < size, "{text} at {size}: measured {w:.2}, ink to {ink:.2}");
        }
    }
    // 20 x (M + W) is wider than 40 x 0.6 em: the old estimate overlapped the next column
    let mw = "MWMWMWMWMWMWMWMWMWMW";
    assert!(ink_right(&format!("{mw} (계속)"), 7.0) > (mw.len() as f64 + 5.0) * 0.6 * 7.0 + 14.0);
    // all ASCII: Courier in both modes, exactly 0.6 em (EP-01 (1F) is 10 letters)
    assert_eq!(sld_text_w("EP-01 (1F)", 7.0, HANGUL), 10.0 * 0.6 * 7.0);
    assert_eq!(sld_text_w("전등 EP", 7.0, ASCII), pdf_ascii("전등 EP").chars().count() as f64 * 0.6 * 7.0);
}

/// The review's uh1 (later-1): a long upper-case name with 20 circuits; its `(계속)`
/// column holds the label's ink with the 18 pt margin, so it cannot reach EP-2's box.
#[test]
fn w6b_long_upper_case_continuation_fits_its_column() {
    let (p, _) = build(&[("MWMWMWMWMWMWMWMWMWMW-MAIN", 20, ""), ("EP-2", 5, "")]);
    let (r, pages, _) = sheets(&p, HANGUL);
    let (_, pw, _) = a3();
    let bus = sld_bus_w(pw);
    let mut seen = 0;
    for pg in &pages {
        for col in &pg.cols {
            let t = sld_col_text(&r, col, HANGUL);
            let need = SLD_LABEL_TXT.0 + ink_right(&t.label, SLD_LABEL_TXT.1) + SLD_COL_MARGIN;
            assert!(pg.col_w >= need.min(bus) - 0.02, "{}: column {:.1} pt, label needs {need:.1}", t.label, pg.col_w);
            seen += usize::from(t.label.ends_with("(계속)"));
        }
    }
    assert_eq!(seen, 1, "21 circuits (20 FCUs and the outlet circuit): one continuation");
}

/// W6b-2 (review must-2): panel names. Hangul mode: as they are; ASCII mode: what is
/// left of them, numbered with the element id when nothing is left; a model panel
/// without a name is `이름 없음 #id` / `NO NAME #id` (not the virtual `LP-1F`); two
/// panels with one name on one level are numbered.
#[test]
fn w6b_panel_names_as_they_are_and_distinct() {
    let (p, ids) = build(&[("전등분전반-동관-1", 2, ""), ("분전반 둘", 20, ""), ("", 2, ""), ("EP-DUP", 2, ""), ("EP-DUP", 2, ""), ("EP(1)\\A", 2, "")]);
    let r = evaluate_kec_project(&p, None);
    let names = |mode| (0..r.panels.len()).map(|i| sld_panel_name(&r, i, mode)).collect::<Vec<_>>();
    let by_id = |id: u64| r.panels.iter().position(|s| s.panel_id == Some(id)).unwrap();
    let h = names(HANGUL);
    assert_eq!(h[by_id(ids[0])], "전등분전반-동관-1");
    assert_eq!(h[by_id(ids[1])], "분전반 둘");
    assert_eq!(h[by_id(ids[2])], format!("이름 없음 #{}", ids[2]));
    assert_eq!(h[by_id(ids[3])], format!("EP-DUP #{}", ids[3]));
    assert_eq!(h[by_id(ids[4])], format!("EP-DUP #{}", ids[4]));
    assert_eq!(h[by_id(ids[5])], "EP(1)\\A");
    // ASCII: `-  -1` is what pdf_ascii leaves (one space per dropped letter after the
    // first ASCII one); `분전반 둘` leaves nothing. 5B-2 (review later-7): a name that
    // lost its Hangul says so with `(KR)`
    let a = names(ASCII);
    assert_eq!(a[by_id(ids[0])], "-  -1(KR)");
    assert_eq!(a[by_id(ids[1])], format!("PANEL(KR) #{}", ids[1]));
    assert_eq!(a[by_id(ids[2])], format!("NO NAME #{}", ids[2]));
    assert_eq!(a[by_id(ids[3])], format!("EP-DUP #{}", ids[3]));
    for n in [&h, &a] {
        let set: std::collections::BTreeSet<&String> = n.iter().collect();
        assert_eq!(set.len(), n.len(), "{n:?}");
        assert!(!n.iter().any(|x| x.starts_with("LP-")), "{n:?}");
    }
    // the box, the continuation and the table use the name
    let col = |pi: usize, first_branch: usize, mode| sld_col_text(&r, &SldCol { panel: pi, first_branch }, mode).label;
    assert_eq!(col(by_id(ids[0]), 0, HANGUL), "전등분전반-동관-1 (1F)");
    assert_eq!(col(by_id(ids[1]), 16, HANGUL), "분전반 둘 (1F) (계속)");
    assert_eq!(col(by_id(ids[1]), 16, ASCII), format!("PANEL(KR) #{} (1F) (CONT.)", ids[1]));
    let (_, _, bodies) = sheets(&p, ASCII);
    let all: Vec<String> = bodies.iter().flat_map(|b| runs(b)).collect();
    for want in [format!("PANEL(KR) #{}", ids[1]), format!("NO NAME #{}", ids[2]), format!("EP-DUP #{}", ids[3]), format!("EP-DUP #{}", ids[4])] {
        assert_eq!(all.iter().filter(|t| **t == want).count(), 1, "table cell {want}: {all:?}");
    }
    // Hangul mode: no Courier text run of a Hangul name is left (they are outlines) and
    // the ASCII names are runs as before
    let (_, _, bodies) = sheets(&p, HANGUL);
    let all: Vec<String> = bodies.iter().flat_map(|b| runs(b)).collect();
    assert!(!all.iter().any(|t| t.starts_with("LP") || t.trim_start().starts_with("-  -1")), "{all:?}");
    assert_eq!(all.iter().filter(|t| **t == format!("EP-DUP #{}", ids[3])).count(), 1);
    // one name on two levels: the level tells them apart, no number
    let mut q = Project::blank();
    q.levels.truncate(1);
    q.levels[0].name = "1F".into();
    q.levels.push(crate::model::Level { name: "2F".into(), elev: 4000.0, height: 4000.0 });
    for l in 0..2 {
        q.add(l, Kind::Panel { p: p2(0.0, 0.0), w: 800.0, d: 300.0, h: 1800.0, rot: 0.0, name: "EP-1".into() });
        q.add(l, Kind::Equip { p: p2(1_000.0, 1_000.0), w: 600.0, d: 400.0, h: 250.0, rot: 0.0, et: EquipType::Fcu, name: "F".into() });
    }
    let r = evaluate_kec_project(&q, None);
    let labels: Vec<String> = (0..2).map(|i| sld_col_text(&r, &SldCol { panel: i, first_branch: 0 }, HANGUL).label).collect();
    assert_eq!(labels, ["EP-1 (1F)", "EP-1 (2F)"]);
    // 5B-2 (review later-3): the table under the diagram tells them apart too
    for mode in [HANGUL, ASCII] {
        let (_, _, bodies) = sheets(&q, mode);
        let all: Vec<String> = bodies.iter().flat_map(|b| runs(b)).collect();
        for want in ["EP-1(1F)", "EP-1(2F)"] {
            assert_eq!(all.iter().filter(|t| *t == want).count(), 1, "{mode:?} table cell {want}: {all:?}");
        }
    }
}

/// 5B-2 (w6b review later-1, its mutant 401): a lighting circuit with one light tagged
/// `W=100` and two not is partly assumed: 100 + 40 + 40 = 180 W, written `0.18kW*`.
#[test]
fn w6b_partly_tagged_lights_are_marked() {
    let mut p = Project::blank();
    p.levels.truncate(1);
    p.levels[0].name = "1F".into();
    p.add(0, Kind::Panel { p: p2(0.0, 0.0), w: 800.0, d: 300.0, h: 1800.0, rot: 0.0, name: "EP-L".into() });
    for (i, note) in ["W=100", "", ""].iter().enumerate() {
        let id = p.add(0, Kind::Light { p: p2(2_000.0 + i as f32 * 1_000.0, 1_000.0), w: 600.0, d: 600.0, z: 2700.0, rot: 0.0 });
        let k = p.index_of(id).unwrap();
        p.elements[k].note = note.to_string();
    }
    let (r, _, bodies) = sheets(&p, ASCII);
    let light = r.panels[0].branches.iter().find(|b| b.load_basis == crate::kecpanel::LOAD_PARTLY_TAG).expect("a partly tagged circuit");
    assert!((light.connected_w - 180.0).abs() < 1e-3, "{}", light.connected_w);
    let t = runs(&bodies[0]);
    assert!(t.iter().any(|x| x.starts_with("0.18kW* CV")), "{t:?}");
    assert!(!t.iter().any(|x| x.starts_with("0.18kW CV")), "{t:?}");
}

/// 5B-2 (w6b review later-1, its mutant 413): the `kW without *` footnote goes by every kW
/// on the sheet, circuits too. With the assumed outlet circuit every panel and building
/// total is marked, so only EP-TAG's tagged FCU circuits (`2.50kW`) are without `*`.
#[test]
fn w6b_unmarked_circuits_alone_keep_their_footnote() {
    let (r, pages, bodies) = sheets(&tagged(2_400.0, false), ASCII);
    assert!(r.panels.iter().all(|p| panel_connected_assumed(p) && panel_demand_assumed(p)));
    assert!(runs(&bodies[0]).iter().any(|x| x.starts_with("2.50kW CV")));
    let n = sld_notes(&r, &pages[0], ASCII).join("\n");
    assert!(n.contains("kW without * = from KW / W tags and run-record demand factors"), "{n}");
}

/// 5B-2 (w6b review later-4): a sheet showing `OUT_OF_RANGE` says what it means; one
/// without does not. 600 kW on one FCU is far above 800AT at 380 V.
#[test]
fn w6b_out_of_range_has_a_footnote() {
    let (big, _) = build(&[("EP-BIG", 1, "KW=600 V=380 PH=3 PF=0.9")]);
    let (r, pages, bodies) = sheets(&big, ASCII);
    let t = runs(&bodies[0]);
    assert!(t.iter().any(|x| x.contains(crate::kecpanel::OUT_OF_RANGE)), "{t:?}");
    let n = sld_notes(&r, &pages[0], ASCII).join("\n");
    assert!(n.contains("OUT_OF_RANGE = the current is above 800AT"), "{n}");
    let (small, _) = build(&[("EP-1", 2, "")]);
    let (r, pages, _) = sheets(&small, ASCII);
    assert!(!sld_notes(&r, &pages[0], ASCII).join("\n").contains("OUT_OF_RANGE ="));
}

/// Review mutant 114: a Hangul text longer than its place is drawn smaller, to fit. The
/// 43-letter name in the table's PANEL cell (0.18 of the block less 12 pt).
#[test]
fn w6b_long_hangul_name_shrinks_to_its_cell() {
    let name = "전등분전반-동관-1-비상발전기-연결-지하2층-기계실-북측-예비회로-제어반";
    let (p, ids) = build(&[(name, 2, "")]);
    let r = evaluate_kec_project(&p, None);
    let pi = r.panels.iter().position(|s| s.panel_id == Some(ids[0])).unwrap();
    assert_eq!(sld_panel_name(&r, pi, HANGUL), name);
    // a 120 pt cell; about 0.9 em a letter at 6 pt is some 190 pt
    let avail = 120.0;
    assert!(ink_right(name, 6.0) > avail * 1.5, "{} > {avail}", ink_right(name, 6.0));
    let size = sld_fit_size(6.0, avail, name, HANGUL);
    assert!(size < 6.0 && ink_right(name, size) <= avail + 0.02, "{size}");
    assert_eq!(sld_fit_size(6.0, avail, "EP-1", HANGUL), 6.0);
}

/// KW=2.5 V=220 PH=1 PF=0.95 on EP-TAG's 5 FCUs, EP-DEF's 5 FCUs untagged (0.4 kW each).
fn tagged(outlet_w: f64, dfs: bool) -> Project {
    let (mut p, _) = build(&[("EP-TAG", 5, "KW=2.5 V=220 PH=1 PF=0.95"), ("EP-DEF", 5, "")]);
    let mut df = json!({ "outlet_w": outlet_w });
    if dfs {
        df = json!({ "outlet_w": outlet_w, "lighting": 0.7, "outlets": 0.6, "power": 0.8 });
    }
    record(&mut p, json!({ "demand_factors": df }));
    p
}

/// W6b-5 (review later-2): `*` only after values with an assumed input. EP-TAG's FCUs
/// are tagged: `2.50kW` with no mark; its outlet circuit (assumed, 2,400 W) is
/// `2.40kW*`, so its demand and connected totals are marked. Without the outlet circuit
/// and with the run record's demand factors EP-TAG has nothing assumed: connected 5 x 2.5
/// = 12.50 kW, demand 12.50 x 0.8 = 10.00 kW, no mark; EP-DEF (5 x 0.4 = 2.00 kW, 1.60
/// kW demand) keeps its marks, and so do the building totals.
#[test]
fn w6b_marks_only_assumed_values() {
    let (r, _, bodies) = sheets(&tagged(2_400.0, false), ASCII);
    let t = runs(&bodies[0]);
    let tag_rows: Vec<&String> = t.iter().filter(|x| x.starts_with("2.50kW")).collect();
    assert_eq!(tag_rows.len(), 5);
    assert!(tag_rows.iter().all(|x| x.starts_with("2.50kW CV")), "{tag_rows:?}");
    assert_eq!(t.iter().filter(|x| x.starts_with("2.40kW* CV")).count(), 2);
    assert_eq!(t.iter().filter(|x| x.starts_with("0.40kW* CV")).count(), 5);
    let ep_tag = r.panels.iter().find(|s| s.panel_tag == "EP-TAG").unwrap();
    assert!(t.contains(&format!("{:.2}*", ep_tag.total_connected_kw)), "{t:?}");
    let (r, _, bodies) = sheets(&tagged(0.0, true), ASCII);
    let t = runs(&bodies[0]);
    let ep_tag = r.panels.iter().find(|s| s.panel_tag == "EP-TAG").unwrap();
    assert_eq!((ep_tag.total_connected_kw, ep_tag.total_demand_kw), (12.5, 10.0));
    assert!(t.contains(&"12.50".to_string()) && t.contains(&"10.00".to_string()), "{t:?}");
    assert!(t.iter().any(|x| x.ends_with(" 10.00kW") && x.contains("AT/")), "EP-TAG box: {t:?}");
    assert!(t.contains(&"2.00*".to_string()) && t.contains(&"1.60*".to_string()), "{t:?}");
    assert!(t.iter().any(|x| x.ends_with(" 1.60kW*") && x.contains("AT/")), "EP-DEF box: {t:?}");
    assert!(t.contains(&"TOTAL 14.50kW* (DEM 11.60kW*)".to_string()), "{t:?}");
    for h in ["CONNECTED (kW)", "DEMAND (kW)"] {
        assert!(t.contains(&h.to_string()), "{h}: {t:?}");
    }
    // tagged loads, no outlet circuit, default demand factors: connected 12.50 with no
    // mark, demand 12.50 x 0.8 (the default power demand factor) = 10.00 marked
    let (_, _, bodies) = sheets(&tagged(0.0, false), ASCII);
    let t = runs(&bodies[0]);
    assert!(t.contains(&"12.50".to_string()) && t.contains(&"10.00*".to_string()), "{t:?}");
    assert!(t.iter().any(|x| x.ends_with(" 10.00kW*") && x.contains("AT/")), "EP-TAG box: {t:?}");
    // every status keeps OK* / NG* (the cable conditions are assumed)
    assert!(t.iter().filter(|x| x.contains("kW") && x.contains(" CV")).all(|x| x.ends_with(" OK*") || x.ends_with(" NG*")));
}

/// W6b-6 (review later-3): footnotes for the marks on the sheet only. The tagged sheet:
/// marked and unmarked kW, assumed feeder lengths (no MDB), OK*, the incomer's Icu and
/// `Isc SC_NOT_CALCULATED`; no `[V]`, no `(계속)`, and not "all defaults". A sheet with
/// a continuation and a virtual panel explains those; a second sheet has no incomer
/// note.
#[test]
fn w6b_footnotes_for_the_marks_on_the_sheet() {
    let (r, pages, _) = sheets(&tagged(0.0, true), ASCII);
    let n = sld_notes(&r, &pages[0], ASCII);
    let all = n.join("\n");
    assert!(all.starts_with("* ASSUMED, NOT FROM THE MODEL: kW* = a load or demand factor assumed"), "{all}");
    assert!(all.contains("kW without * = from KW / W tags and run-record demand factors"), "{all}");
    assert!(all.contains("L=..m* = feeder length assumed") && !all.contains("L=..m without *"), "{all}");
    assert!(all.contains("OK* / NG* = KEC check on assumed cable conditions"), "{all}");
    assert!(all.contains("Icu kA* = breaking capacity assumed by breaker frame size."), "{all}");
    assert!(all.contains(&format!("Isc {} = no transformer kVA and %Z", crate::kecpanel::SC_NOT_CALCULATED)), "{all}");
    assert!(!all.contains("[V]") && !all.contains("CONT.") && !all.contains("type defaults"), "{all}");
    // every kW untagged: no "without *" line
    let (p, _) = build(&[("EP-1", 3, "")]);
    let r = evaluate_kec_project(&p, None);
    let n = sld_notes(&r, &sld_pages(&r, sld_bus_w(a3().1), ASCII)[0], ASCII).join("\n");
    assert!(n.contains("kW* = ") && !n.contains("kW without *"), "{n}");
    // a continuation and a virtual panel (2F has an FCU and no panel); with transformer
    // data the Isc is a calculated current, not a breaking capacity
    let (mut p, _) = build(&[("EP-BIG", 40, "")]);
    p.levels.push(crate::model::Level { name: "2F".into(), elev: 4000.0, height: 4000.0 });
    p.add(1, Kind::Equip { p: p2(1_000.0, 1_000.0), w: 600.0, d: 400.0, h: 250.0, rot: 0.0, et: EquipType::Fcu, name: "F2".into() });
    record(&mut p, json!({ "transformer_kva": 1000, "transformer_z_pct": 5 }));
    let (r, pages, bodies) = sheets(&p, HANGUL);
    let n = sld_notes(&r, &pages[0], HANGUL).join("\n");
    assert!(n.contains("[V] = VIRTUAL") && n.contains("(계속) = 앞 칸 분전반의 이어지는 회로"), "{n}");
    assert!(n.contains("Isc kA* = fault current calculated, not a breaking capacity"), "{n}");
    assert!(runs(&bodies[0]).iter().any(|t| t.starts_with("* ASSUMED")));
    if pages.len() > 1 {
        let n2 = sld_notes(&r, &pages[1], HANGUL).join("\n");
        assert!(!n2.contains("Icu") && !n2.contains("Isc"), "{n2}");
    }
}

/// Review mutant 108: the feeder text shows the feeder's own drop, the MAIN row `DropPct`
/// of panel-schedule.csv, not the panel's largest total (which adds a branch).
#[test]
fn w6b_feeder_text_is_the_feeder_drop() {
    let (p, _) = build(&[("EP-TAG", 5, "KW=2.5 V=220 PH=1 PF=0.95")]);
    let r = evaluate_kec_project(&p, None);
    let csv = crate::kecpanel::export_kec_panel_schedule_csv(&r);
    let main: Vec<&str> = csv.lines().find(|l| l.starts_with("EP-TAG,1F,0,MAIN,")).unwrap().split(',').collect();
    let drop = main[20];
    let t = sld_col_text(&r, &SldCol { panel: 0, first_branch: 0 }, ASCII);
    let f = t.feeder.unwrap();
    assert!(f.ends_with(&format!(" {drop}%")), "{f} vs MAIN DropPct {drop}");
    assert_ne!(format!("{:.2}", r.panels[0].max_total_drop_pct), drop, "the largest total is not the feeder drop here");
}

/// Review mutant 110: each branch shows its own KEC result. Transformer 500 kVA, 5 %:
/// 500 / (1.732 x 0.38 x 0.05) = 15.19 kA at the secondary, a little less at EP-1 after
/// its feeder. AHU-5 (KW=5, 380 V 3P, PF 0.85): 8.9 A, 15AT/50AF, Icu 10 kA by frame:
/// below the fault level, NG; AHU-40 (KW=40): 71.5 A, 75AT/100AF, Icu 18 kA: OK. The
/// panel is NG.
#[test]
fn w6b_branch_status_is_its_own() {
    let mut p = Project::blank();
    p.levels.truncate(1);
    p.levels[0].name = "1F".into();
    p.add(0, Kind::Panel { p: p2(0.0, 0.0), w: 800.0, d: 300.0, h: 1800.0, rot: 0.0, name: "EP-1".into() });
    for (name, note, y) in [("AHU-5", "KW=5 V=380 PH=3 PF=0.85", 3_000.0), ("AHU-40", "KW=40 V=380 PH=3 PF=0.85", 6_000.0)] {
        let id = p.add(0, Kind::Equip { p: p2(3_000.0, y), w: 600.0, d: 600.0, h: 1600.0, rot: 0.0, et: EquipType::Ahu, name: name.into() });
        let k = p.index_of(id).unwrap();
        p.elements[k].note = note.into();
    }
    record(&mut p, json!({ "transformer_kva": 500, "transformer_z_pct": 5 }));
    let r = evaluate_kec_project(&p, None);
    assert_eq!(r.panels[0].kec_status, crate::kecpanel::KecCheckStatus::NgOnAssumedValues);
    let t = sld_col_text(&r, &SldCol { panel: 0, first_branch: 0 }, ASCII);
    let row = |n: &str| t.rows.iter().find(|x| x[2] == n).unwrap().clone();
    let sel = |n: &str| r.panels[0].branches.iter().find(|b| b.circuit_name == n).unwrap().selection.clone();
    assert_eq!((sel("AHU-5").af_a, sel("AHU-40").af_a), (50, 100));
    assert!(row("AHU-5")[1].ends_with(" NG*"), "{:?} {:?}", row("AHU-5"), sel("AHU-5"));
    assert!(row("AHU-40")[1].ends_with(" OK*"), "{:?} {:?}", row("AHU-40"), sel("AHU-40"));
}

/// Review mutant 111: the feeder text counts for the column width. EP-FAR is fed from the
/// MDB 900 m away by |dx|+|dy| (MDB_MANHATTAN), its one tagged load and no outlet
/// circuit: the feeder line is the column's longest text.
#[test]
fn w6b_feeder_text_sets_the_column_width() {
    let mut p = Project::blank();
    p.levels.truncate(1);
    p.levels[0].name = "1F".into();
    let m = p.add(0, Kind::Panel { p: p2(0.0, 0.0), w: 800.0, d: 300.0, h: 1800.0, rot: 0.0, name: "MDB".into() });
    let k = p.index_of(m).unwrap();
    p.elements[k].note = "ROLE=MDB".into();
    p.add(0, Kind::Panel { p: p2(900_000.0, 0.0), w: 800.0, d: 300.0, h: 1800.0, rot: 0.0, name: "EP".into() });
    let id = p.add(0, Kind::Equip { p: p2(901_000.0, 1_000.0), w: 600.0, d: 600.0, h: 1600.0, rot: 0.0, et: EquipType::Ahu, name: "A".into() });
    let k = p.index_of(id).unwrap();
    p.elements[k].note = "KW=30 V=380 PH=3 PF=0.85".into();
    record(&mut p, json!({ "demand_factors": { "outlet_w": 0 } }));
    let r = evaluate_kec_project(&p, None);
    let pi = r.panels.iter().position(|s| s.panel_tag == "EP").unwrap();
    assert_eq!(r.panels[pi].feeder_length_basis, crate::kecpanel::FEEDER_MDB_MANHATTAN);
    let col = SldCol { panel: pi, first_branch: 0 };
    let t = sld_col_text(&r, &col, ASCII);
    let f = t.feeder.clone().unwrap();
    assert!(f.contains(" L=900m* "), "{f}");
    let fw = SLD_FEEDER_TXT.0 + f.len() as f64 * 0.6 * SLD_FEEDER_TXT.1;
    let others = [(SLD_LABEL_TXT, &t.label), (SLD_BOX2_TXT, &t.box2)].iter().map(|((i, z), s)| i + s.len() as f64 * 0.6 * z).chain(t.rows.iter().flat_map(|r| [SLD_ROW1_TXT.0 + r[0].len() as f64 * 0.6 * SLD_ROW1_TXT.1, SLD_ROW2_TXT.0 + r[1].len() as f64 * 0.6 * SLD_ROW2_TXT.1, SLD_ROW2_TXT.0 + r[2].len() as f64 * 0.6 * SLD_ROW2_TXT.1])).fold(0.0, f64::max);
    assert!(fw > others, "feeder {fw:.1} pt is the longest ({others:.1}): {t:?}", t = (&t.label, &t.box2, &f, &t.rows));
    assert!((sld_col_width(&r, &col, ASCII, 10_000.0) - (fw + SLD_COL_MARGIN)).abs() < 1e-9);
}
