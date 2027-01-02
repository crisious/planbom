//! Stage 5 O12: the CSV files a person opens all start with U+FEFF (EF BB BF)
//! and are written by `csv_file`. The expected bytes are written out by hand.

use crate::model::{csv_file, csv_records};

#[test]
fn o12_csv_file_marks_utf8_and_quotes_cells() {
    let rows = vec![vec!["1".to_string(), "x\"y".to_string()], vec!["두\n줄".to_string(), String::new()], vec![], vec!["a\rb".to_string()]];
    let text = csv_file(&["a", "b,c"], &rows);
    assert_eq!(text, "\u{FEFF}a,\"b,c\"\n1,\"x\"\"y\"\n\"두\n줄\",\n\n\"a\rb\"\n");
    assert_eq!(&text.as_bytes()[..3], &[0xEF, 0xBB, 0xBF]);
    // what csv_file wrote reads back cell by cell
    let back = csv_records(&text);
    assert_eq!(back[0], ["a", "b,c"]);
    assert_eq!(&back[1..], &rows[..]);
}

/// Test 29: each of the six starts with EF BB BF, once; a sheet of one table
/// keeps the header's width in every row, with commas in names.
#[test]
fn o12_the_six_csv_files_start_with_the_mark() {
    let mut p = crate::sample::sample_project();
    for l in &mut p.levels {
        l.name = format!("{}, 동", l.name);
    }
    p.ensure_guid();
    let est = crate::kestimate::compute_korean_estimate(&p, &Default::default());
    let kec = crate::kecpanel::evaluate_kec_project(&p, None);
    let mut files = vec![
        ("tab", crate::hvacload::export_tab_balancing_csv(&p)),
        ("panel", crate::kecpanel::export_kec_panel_schedule_csv(&kec)),
        ("spool", crate::fabspool::export_spool_schedule_csv(&p)),
        ("4d", crate::kestimate::export_4d_schedule_csv(&crate::kestimate::build_project_4d_schedule(&p))),
        ("estimate", crate::kestimate::export_estimate_csv(&est)),
    ];
    files.extend(crate::openbim::export_cobie24_csvs(&p, "T", "2027-01-01T00:00:00").into_iter().map(|(_, t)| ("cobie", t)));
    assert_eq!(files.len(), 15);
    for (what, text) in &files {
        let b = text.as_bytes();
        assert_eq!(&b[..3], &[0xEF, 0xBB, 0xBF], "{what}");
        assert_ne!(&b[3..6], &[0xEF, 0xBB, 0xBF], "{what}: one mark");
        // a COBie sheet with nothing to list is its header alone
        assert!(text.lines().count() >= if *what == "cobie" { 1 } else { 2 }, "{what} has rows");
        if *what == "estimate" {
            continue;
        }
        // one table: every record as wide as the header (a comma in a name is quoted)
        let rec = csv_records(text);
        assert!(rec.iter().all(|r| r.len() == rec[0].len()), "{what}: {:?}", rec.iter().map(|r| r.len()).collect::<Vec<_>>());
    }
    let cobie_rows: usize = files.iter().filter(|(w, _)| *w == "cobie").map(|(_, t)| t.lines().count() - 1).sum();
    assert!(cobie_rows >= 10, "cobie rows {cobie_rows}");
    // the two writers that format their rows first: the file is those rows, unchanged
    assert_eq!(crate::kecpanel::export_kec_panel_schedule_csv(&kec), format!("\u{FEFF}{}", crate::kecpanel::kec_panel_schedule_body(&kec)));
    assert_eq!(crate::kestimate::export_estimate_csv(&est), format!("\u{FEFF}{}", crate::kestimate::estimate_csv_body(&est)));
}
