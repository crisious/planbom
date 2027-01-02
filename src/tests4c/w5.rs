//! 4C W5: the single-line diagram on as many sheets as it needs (rule E11, test 16,
//! plan 1.1 E11, 1.3-3 and 5 W5).
//!
//! - Column width = the right end of the sheet's longest column text + 18 pt (plan
//!   1.3-3, not rule 11's fixed 98 pt), columns per sheet = floor(bus / column width).
//! - A panel with more than 16 branches goes on in the next column, its name ending in
//!   `(계속)` (`(CONT.)` in the ASCII text mode).
//! - The incomer only on the first SLD sheet; the next ones read `모선 계속` and the
//!   number of the sheet before (`BUS CONTINUED FROM SHEET nn`).
//! - Every panel and circuit exactly once, no text overlapping, phase and supply shown.
use super::*;
use crate::kecpanel::{evaluate_kec_project, KecProjectReport};
use crate::model::{p2, EquipType, Kind, Project};

const ASCII: PdfTextMode = PdfTextMode::Base14Ascii;
const HANGUL: PdfTextMode = PdfTextMode::VectorHangulOutline;

type Text = (f64, f64, f64, String);

struct Sheet {
    texts: Vec<Text>,
    body: String,
}

fn a3() -> (PdfPlotConfig, f64, f64) {
    let cfg = PdfPlotConfig { paper: PaperSize::A3Landscape, ..Default::default() };
    let (pw, ph) = cfg.paper.size_pt();
    (cfg, pw, ph)
}

fn texts_of(body: &str) -> Vec<Text> {
    let mut out = Vec::new();
    for line in body.lines() {
        let Some(rest) = line.strip_prefix("BT /") else { continue };
        let parts: Vec<&str> = rest.splitn(6, ' ').collect();
        if parts.len() < 6 {
            continue;
        }
        let lit = parts[5].trim_start_matches("Td (");
        let lit = lit.strip_suffix(") Tj ET").unwrap_or(lit);
        let mut txt = String::new();
        let mut esc = false;
        for c in lit.chars() {
            if esc || c != '\\' {
                txt.push(c);
                esc = false;
            } else {
                esc = true;
            }
        }
        out.push((parts[3].parse().unwrap(), parts[4].parse().unwrap(), parts[1].parse().unwrap(), txt));
    }
    out
}

fn sheets(p: &Project, mode: PdfTextMode) -> (KecProjectReport, Vec<SldPage>, Vec<Sheet>) {
    let r = evaluate_kec_project(p, None);
    let (cfg, pw, ph) = a3();
    let pages = sld_pages(&r, sld_bus_w(pw), mode);
    let opts = PdfPlotExtOptions { text_mode: mode, ..Default::default() };
    let n = pages.len();
    let sh = pages
        .iter()
        .map(|pg| {
            let mut st = PdfStream::new();
            draw_sld_sheet(&mut st, &cfg, &opts, &r, pg, pg.index + 1, n, pw, ph);
            let body = String::from_utf8(st.finish()).unwrap();
            Sheet { texts: texts_of(&body), body }
        })
        .collect();
    (r, pages, sh)
}

fn all(sh: &[Sheet]) -> Vec<&String> {
    sh.iter().flat_map(|s| s.texts.iter().map(|t| &t.3)).collect()
}

fn count(sh: &[Sheet], want: &str) -> usize {
    all(sh).iter().filter(|t| t.as_str() == want).count()
}

/// Overlapping text pairs on one sheet (Courier: 0.6 em per character).
fn overlaps(t: &[Text]) -> Vec<(String, String)> {
    let b: Vec<(f64, f64, f64, f64)> =
        t.iter().map(|(x, y, sz, s)| (*x, *x + s.chars().count() as f64 * 0.6 * sz, *y - 0.2 * sz, *y + 0.8 * sz)).collect();
    let mut out = Vec::new();
    for i in 0..b.len() {
        for j in i + 1..b.len() {
            let ox = b[i].1.min(b[j].1) - b[i].0.max(b[j].0);
            let oy = b[i].3.min(b[j].3) - b[i].2.max(b[j].2);
            if ox > 0.01 && oy > 0.01 {
                out.push((t[i].3.clone(), t[j].3.clone()));
            }
        }
    }
    out
}

/// No overlap and every text run inside the drawing frame, on every sheet.
fn assert_clean(sh: &[Sheet]) {
    let (_, pw, _) = a3();
    let right = pw - 10.0 * MM_TO_PT - 3.0 * MM_TO_PT;
    for (i, s) in sh.iter().enumerate() {
        let o = overlaps(&s.texts);
        assert!(o.is_empty(), "sheet {}: {} overlapping pairs, first {:?}", i + 1, o.len(), o.first());
        for (x, _, sz, t) in &s.texts {
            let end = x + t.chars().count() as f64 * 0.6 * sz;
            assert!(*x >= 0.0 && end <= right + 0.01, "sheet {}: {t:?} from {x:.1} to {end:.1} pt, frame ends {right:.1}", i + 1);
        }
    }
}

/// `n` model panels 20 m apart on level 0 ("1F"), each with `loads` FCUs next to it.
/// Every FCU is a circuit of its own and every panel has the outlet circuit, so a
/// panel has `loads + 1` branches.
fn panels(n: usize, loads: usize) -> Project {
    let mut p = Project::blank();
    p.levels[0].name = "1F".into();
    for i in 0..n {
        let x = i as f32 * 20_000.0;
        p.add(0, Kind::Panel { p: p2(x, 0.0), w: 800.0, d: 300.0, h: 1800.0, rot: 0.0, name: format!("EP-{:02}", i + 1) });
        for j in 0..loads {
            p.add(0, Kind::Equip { p: p2(x + 1_000.0, 1_000.0 + j as f32 * 300.0), w: 600.0, d: 400.0, h: 250.0, rot: 0.0, et: EquipType::Fcu, name: format!("FCU-{:02}-{:02}", i + 1, j + 1) });
        }
    }
    p
}

/// Test 16 with plan 1.3-3's widths: A3, 10, 14, 15 and 21 panels of 3 branches.
/// The widest column text is the feeder `CV 2.5mm2 L=21m* 0.04%` kind (6.2 pt, indent
/// 6) or the breaker line `C1 L1 ELCB 30mA 20AT/50AF` (5.4 pt, indent 21): hand values
/// below. Bus 1052.85 pt.
#[test]
fn w5_test16_sheet_count_from_text_width() {
    let (_, pw, _) = a3();
    let bus = sld_bus_w(pw);
    assert!((bus - 1052.85).abs() < 0.01, "bus {bus}");
    let mut got = Vec::new();
    for n in [10, 14, 15, 21] {
        let (r, pages, sh) = sheets(&panels(n, 2), ASCII);
        assert_eq!(r.panels.len(), n);
        for pg in &pages {
            // the width is the widest text of the sheet + 18 pt ...
            let widest = pg
                .cols
                .iter()
                .map(|c| {
                    let t = sld_col_text(&r, c, ASCII);
                    let mut m = SLD_LABEL_TXT.0 + 0.6 * SLD_LABEL_TXT.1 * t.label.len() as f64;
                    m = m.max(SLD_BOX2_TXT.0 + 0.6 * SLD_BOX2_TXT.1 * t.box2.len() as f64);
                    m = m.max(t.feeder.as_ref().map_or(0.0, |f| SLD_FEEDER_TXT.0 + 0.6 * SLD_FEEDER_TXT.1 * f.len() as f64));
                    for row in &t.rows {
                        m = m.max(SLD_ROW1_TXT.0 + 0.6 * SLD_ROW1_TXT.1 * row[0].len() as f64);
                        m = m.max(SLD_ROW2_TXT.0 + 0.6 * SLD_ROW2_TXT.1 * row[1].len().max(row[2].len()) as f64);
                    }
                    m
                })
                .fold(0.0, f64::max);
            assert!((pg.col_w - (widest + 18.0)).abs() < 1e-9, "col_w {} vs {}", pg.col_w, widest + 18.0);
            // ... and a sheet holds floor(bus / width) columns
            assert!(pg.cols.len() <= (bus / pg.col_w).floor() as usize);
        }
        let per = (bus / pages[0].col_w).floor() as usize;
        assert_eq!(pages.len(), n.div_ceil(per), "{n} panels, {per} per sheet");
        assert_eq!(count(&sh, "MAIN BUSBAR 3P4W 380/220V SUPPLY LV"), pages.len());
        got.push((n, pages[0].col_w, per, pages.len()));
        assert_clean(&sh);
    }
    // hand values: the widest text is the breaker line of 25 characters,
    // 21 + 0.6 x 5.4 x 25 = 102.0, + 18 = 120.0 pt; floor(1052.85 / 120.0) = 8 per sheet:
    // 10 -> 2, 14 -> 2, 15 -> 2, 21 -> 3 sheets (rule 11's 98 pt gave 1, 2, 2, 3)
    let sheets_only: Vec<(usize, usize, usize)> = got.iter().map(|g| (g.0, g.2, g.3)).collect();
    assert_eq!(sheets_only, vec![(10, 8, 2), (14, 8, 2), (15, 8, 2), (21, 8, 3)], "{got:?}");
    for g in &got {
        assert!((g.1 - 120.0).abs() < 1e-9, "{got:?}");
    }
}

/// Every panel box and every circuit exactly once, the incomer once (first sheet), the
/// next sheets with the bus continued and the sheet before.
#[test]
fn w5_every_panel_and_circuit_once() {
    let (r, pages, sh) = sheets(&panels(21, 2), ASCII);
    assert_eq!(pages.len(), 3);
    for i in 1..=21 {
        assert_eq!(count(&sh, &format!("EP-{i:02} (1F)")), 1, "box EP-{i:02}");
        assert_eq!(count(&sh, &format!("EP-{i:02}")), 1, "table EP-{i:02}");
        for j in 1..=2 {
            assert_eq!(count(&sh, &format!("FCU-{i:02}-{j:02}")), 1, "circuit FCU-{i:02}-{j:02}");
        }
    }
    let branches: usize = r.panels.iter().map(|p| p.branches.len()).sum();
    let lines = all(&sh).into_iter().filter(|t| t.starts_with('C') && [" L1 ", " L2 ", " L3 ", " 3P "].iter().any(|ph| t.contains(ph))).count();
    assert_eq!(lines, branches);
    assert_eq!(count(&sh, "Power Outlets"), 21);
    let mains: Vec<usize> = sh.iter().map(|s| s.texts.iter().filter(|t| t.3.starts_with("MAIN MCCB") || t.3.starts_with("MAIN OUT_OF_RANGE")).count()).collect();
    assert_eq!(mains, vec![1, 0, 0]);
    for (k, s) in sh.iter().enumerate() {
        let cont: Vec<&Text> = s.texts.iter().filter(|t| t.3.starts_with("BUS CONTINUED FROM SHEET")).collect();
        if k == 0 {
            assert!(cont.is_empty());
        } else {
            assert_eq!(cont.len(), 1);
            assert_eq!(cont[0].3, format!("BUS CONTINUED FROM SHEET {k:02}"));
        }
    }
    // in the Hangul mode the same, the continuation words as outlines
    let (_, hp, hs) = sheets(&panels(21, 2), HANGUL);
    assert_eq!(hp.len(), 3);
    assert_eq!(count(&hs, "EP-01 (1F)"), 1);
    assert!(hs.iter().all(|s| s.texts.iter().all(|t| !t.3.starts_with("BUS CONTINUED"))));
    assert!(hs[1].body.contains("\nh\nf\n") && hs[2].body.contains("\nh\nf\n"), "모선 계속 outlines");
}

/// A panel with 40 branches: three columns, the second and third `(계속)`, the totals
/// only in the first; every circuit once.
#[test]
fn w5_long_panel_goes_on_in_the_next_column() {
    let mut p = panels(3, 2);
    for j in 0..38 {
        p.add(0, Kind::Equip { p: p2(1_000.0, 20_000.0 + j as f32 * 300.0), w: 600.0, d: 400.0, h: 250.0, rot: 0.0, et: EquipType::Fcu, name: format!("EX-{j:02}") });
    }
    let (r, pages, sh) = sheets(&p, ASCII);
    let ep1 = r.panels.iter().position(|x| x.panel_tag == "EP-01").unwrap();
    let n = r.panels[ep1].branches.len();
    assert_eq!(n, 41);
    let cols: Vec<&SldCol> = pages.iter().flat_map(|pg| &pg.cols).filter(|c| c.panel == ep1).collect();
    assert_eq!(cols.iter().map(|c| c.first_branch).collect::<Vec<_>>(), vec![0, 16, 32]);
    assert_eq!(count(&sh, "EP-01 (1F)"), 1);
    assert_eq!(count(&sh, "EP-01 (1F) (CONT.)"), 2);
    assert_eq!(count(&sh, "C17-C32 OF 41"), 1);
    assert_eq!(count(&sh, "C33-C41 OF 41"), 1);
    for j in 0..38 {
        assert_eq!(count(&sh, &format!("EX-{j:02}")), 1);
    }
    // the panel total once in its box (and once in the table)
    let total = format!("{:.2}kW*", r.panels[ep1].total_demand_kw);
    assert_eq!(all(&sh).iter().filter(|t| t.starts_with("MCCB ") && t.ends_with(&total)).count(), 1);
    assert_clean(&sh);
}

/// Very long panel and circuit names, a parallel feeder, `OUT_OF_RANGE` and the item to
/// confirm: all shown, nothing overlapping, nothing outside the frame.
#[test]
fn w5_long_names_parallel_out_of_range_and_confirm() {
    let long_panel = format!("EP-{}", "X".repeat(70));
    let long_circuit = format!("AHU-{}", "Y".repeat(150));
    let mut p = Project::blank();
    p.levels[0].name = "1F".into();
    p.add(0, Kind::Panel { p: p2(0.0, 0.0), w: 800.0, d: 300.0, h: 1800.0, rot: 0.0, name: long_panel.clone() });
    let a = p.add(0, Kind::Equip { p: p2(1_000.0, 1_000.0), w: 1000.0, d: 1000.0, h: 1600.0, rot: 0.0, et: EquipType::Ahu, name: long_circuit.clone() });
    let i = p.index_of(a).unwrap();
    p.elements[i].note = "KW=150 V=380 PH=3 PF=0.85".into();
    p.add(0, Kind::Panel { p: p2(40_000.0, 0.0), w: 800.0, d: 300.0, h: 1800.0, rot: 0.0, name: "EP-BIG".into() });
    let b = p.add(0, Kind::Equip { p: p2(41_000.0, 1_000.0), w: 1000.0, d: 1000.0, h: 1600.0, rot: 0.0, et: EquipType::Chiller, name: "CH-HUGE".into() });
    let i = p.index_of(b).unwrap();
    p.elements[i].note = "KW=900 V=380 PH=3 PF=0.85".into();
    p.add(0, Kind::Panel { p: p2(80_000.0, 0.0), w: 800.0, d: 300.0, h: 1800.0, rot: 0.0, name: "EP-PAR".into() });
    let c = p.add(0, Kind::Equip { p: p2(81_000.0, 1_000.0), w: 1000.0, d: 1000.0, h: 1600.0, rot: 0.0, et: EquipType::Chiller, name: "CH-PAR".into() });
    let i = p.index_of(c).unwrap();
    p.elements[i].note = "KW=400 V=380 PH=3 PF=0.85".into();
    let (r, _, sh) = sheets(&p, ASCII);
    let par = r.panels.iter().find(|x| x.panel_tag == "EP-PAR").unwrap();
    assert!(par.main_breaker.cable_runs > 1, "parallel feeder: {:?}", par.main_breaker.cable_text());
    let feeder = format!("CV {}mm2 L=", par.main_breaker.cable_text());
    assert_eq!(all(&sh).iter().filter(|t| t.starts_with(&feeder)).count(), 1, "{feeder}");
    let big = r.panels.iter().find(|x| x.panel_tag == "EP-BIG").unwrap();
    assert!(big.branches.iter().any(|b| b.selection.out_of_range));
    assert!(all(&sh).iter().any(|t| t.contains("CH-HUGE")));
    assert!(all(&sh).iter().any(|t| t.starts_with('C') && t.ends_with(" OUT_OF_RANGE")), "branch OUT_OF_RANGE");
    assert!(r.incomer.as_ref().is_some_and(|i| i.confirm.is_some()));
    assert!(all(&sh).iter().any(|t| t.starts_with("MAIN OUT_OF_RANGE")));
    assert!(all(&sh).iter().any(|t| t.contains("CONFIRM_SUPPLY_MODE")));
    assert_eq!(count(&sh, &format!("{long_panel} (1F)")), 1);
    assert_eq!(count(&sh, &long_circuit), 1);
    assert_clean(&sh);
}

/// Phase on every branch line and the supply mode of the run record on every sheet.
#[test]
fn w5_phase_and_supply_on_every_sheet() {
    let mut p = panels(12, 3);
    if p.run_table.rows.is_empty() {
        let row: crate::runtable::Row = serde_json::from_value(serde_json::json!({ "level": 0 })).unwrap();
        p.run_table.rows.push(row);
    }
    for row in &mut p.run_table.rows {
        row.engineering.0.insert("supply_mode".into(), serde_json::json!("hv"));
    }
    let (r, pages, sh) = sheets(&p, ASCII);
    assert_eq!(r.supply_mode, crate::kecpanel::KecSupplyMode::HighVoltageSubstation);
    assert!(pages.len() >= 2);
    assert_eq!(count(&sh, "MAIN BUSBAR 3P4W 380/220V SUPPLY HV"), pages.len());
    assert!(all(&sh).iter().any(|t| t.starts_with("SUPPLY HV ")));
    for s in &sh {
        for t in s.texts.iter().map(|t| &t.3).filter(|t| t.starts_with('C') && t.contains("AT/")) {
            let phase = t.split(' ').nth(1).unwrap();
            assert!(["L1", "L2", "L3", "3P"].contains(&phase), "{t}");
        }
    }
}

/// Full columns of 16 branches leave room for 6 table rows; the table then goes on in
/// a second block beside it and still lists every panel of the sheet once.
#[test]
fn w5_table_lists_every_panel_of_the_sheet() {
    let (r, pages, sh) = sheets(&panels(9, 15), ASCII);
    assert!(r.panels.iter().all(|x| x.branches.len() == 16));
    for i in 1..=9 {
        assert_eq!(count(&sh, &format!("EP-{i:02}")), 1, "table EP-{i:02}");
    }
    assert!(pages[0].cols.len() > 6, "{} columns", pages[0].cols.len());
    assert!(sh[0].texts.iter().filter(|t| t.3 == "PANEL").count() == 2, "two blocks");
    assert!(all(&sh).iter().all(|t| !t.contains("MORE PANELS")));
    assert_clean(&sh);
}

/// The block layout: up to three blocks, then `외 N면` for the rest.
#[test]
fn w5_table_layout_counts_what_does_not_fit() {
    // (listed, room) -> (blocks, shown, more, rows per block)
    assert_eq!(sld_table_layout(5, 6), (1, 5, 0, 5));
    assert_eq!(sld_table_layout(6, 6), (1, 6, 0, 6));
    assert_eq!(sld_table_layout(7, 6), (2, 7, 0, 4));
    assert_eq!(sld_table_layout(18, 6), (3, 18, 0, 6));
    assert_eq!(sld_table_layout(19, 6), (3, 17, 2, 6));
    assert_eq!(sld_table_layout(4, 1), (3, 2, 2, 1));
    assert_eq!(sld_table_layout(0, 6), (1, 0, 0, 1));
}

/// The SLD sheets of the PDF are exactly `sld_pages`, counted before drawing, and every
/// sheet number reads `nn/total`.
#[test]
fn w5_pdf_sheet_total_counts_the_sld_sheets() {
    let p = panels(21, 2);
    // 5B-2 V9: A3 chosen; left to itself the set of 21 panels 20 m apart (a 400 m plan) goes
    // on A1, where the wider bus takes the circuits in two sheets
    let base = PdfPlotExtOptions { include_sections: false, include_mech_detail: false, include_spool_iso: false, include_sld: false, text_mode: ASCII, paper: Some(PaperSize::A3Landscape), ..Default::default() };
    let with = PdfPlotExtOptions { include_sld: true, ..base.clone() };
    let without_pages = count_pdf_pages(&export_project_pdf_ext(&p, &base));
    let bytes = export_project_pdf_ext(&p, &with);
    let pages = count_pdf_pages(&bytes);
    assert_eq!(pages, without_pages + 3);
    let text = String::from_utf8_lossy(&bytes);
    for k in 1..=pages {
        assert!(text.contains(&format!("SHEET {k:02}/{pages:02}")), "sheet {k}");
    }
    // the SLD sheets are the last three: the second and third name the one before
    assert!(text.contains(&format!("BUS CONTINUED FROM SHEET {:02}", without_pages + 1)));
    assert!(text.contains(&format!("BUS CONTINUED FROM SHEET {:02}", without_pages + 2)));
}

/// Writes the PDFs looked at by eye (4C W5): `SLD_OUT` folder, models from `NAMEDDIR`.
/// Each file gets `<name>.json` with the SLD sheet numbers (first, last).
#[test]
#[ignore = "writes the review PDFs"]
fn w5_write_review_pdfs() {
    let out = std::path::PathBuf::from(std::env::var("SLD_OUT").expect("SLD_OUT"));
    let named = std::path::PathBuf::from(std::env::var("NAMEDDIR").expect("NAMEDDIR"));
    let read = |k: &str| crate::model::read_project(&std::fs::read(named.join(format!("{k}.planbom"))).unwrap()).unwrap();
    let mut parallel = panels(3, 2);
    let c = parallel.add(0, Kind::Equip { p: p2(41_000.0, 1_000.0), w: 1000.0, d: 1000.0, h: 1600.0, rot: 0.0, et: EquipType::Chiller, name: "CH-PAR".into() });
    let i = parallel.index_of(c).unwrap();
    parallel.elements[i].note = "KW=400 V=380 PH=3 PF=0.85".into();
    let models = [("o28x20-3f", read("o28x20-3f")), ("b80x50-10f", read("b80x50-10f")), ("parallel-feeder", parallel), ("panels-21", panels(21, 2))];
    for (name, p) in &models {
        let off = PdfPlotExtOptions { include_sections: false, include_mech_detail: false, include_spool_iso: false, include_sld: false, ..Default::default() };
        let on = PdfPlotExtOptions { include_sld: true, ..off.clone() };
        let first = count_pdf_pages(&export_project_pdf_ext(p, &off)) + 1;
        let bytes = export_project_pdf_ext(p, &on);
        let last = count_pdf_pages(&bytes);
        std::fs::write(out.join(format!("{name}.pdf")), &bytes).unwrap();
        let r = evaluate_kec_project(p, None);
        let runs: Vec<String> = r.panels.iter().filter(|x| x.main_breaker.cable_runs > 1).map(|x| format!("{} {}", x.panel_tag, x.main_breaker.cable_text())).collect();
        std::fs::write(out.join(format!("{name}.json")), serde_json::json!({"first": first, "last": last, "panels": r.panels.len(), "parallel_feeders": runs}).to_string()).unwrap();
    }
}

/// A panel name longer than its table cell is drawn smaller to fit (W5 mutation W11):
/// the name is in the table once, below the 6 pt of the table, and nothing overlaps.
#[test]
fn w5_long_name_shrinks_in_the_table() {
    // 400 letters: wider than the bus (1052.85 pt) at every SLD size, so the column
    // label and the table cell must both shrink (W5 review: W11 survived at 120)
    let long_panel = format!("EP-{}", "Z".repeat(400));
    let mut p = Project::blank();
    p.levels[0].name = "1F".into();
    p.add(0, Kind::Panel { p: p2(0.0, 0.0), w: 800.0, d: 300.0, h: 1800.0, rot: 0.0, name: long_panel.clone() });
    p.add(0, Kind::Equip { p: p2(1_000.0, 1_000.0), w: 600.0, d: 400.0, h: 250.0, rot: 0.0, et: EquipType::Fcu, name: "FCU-1".into() });
    let (_, _, sh) = sheets(&p, ASCII);
    let cell: Vec<&Text> = sh.iter().flat_map(|s| &s.texts).filter(|t| t.3 == long_panel).collect();
    assert_eq!(cell.len(), 1, "the table row");
    assert!(cell[0].2 < 6.0 - 1e-6, "shrunk: {} pt", cell[0].2);
    assert_clean(&sh);
}
