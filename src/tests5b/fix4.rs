//! 5B-2 fix 4: tag cells measured as drawn (NanumGothic outlines in the Hangul text
//! mode, not 0.6 em a character), cut in the middle so tags that differ only at their end
//! stay apart, and BWO leaders kept off other numbers, marks and leaders (and labels off
//! the leaders). Expected values are worked by hand.
use super::tests5b_v10::{page_streams, tj};
use super::*;
use crate::model::{EquipType, Level};

fn hangul() -> PdfPlotExtOptions {
    PdfPlotExtOptions {
        text_mode: PdfTextMode::VectorHangulOutline,
        include_sections: false,
        include_spool_iso: false,
        include_sld: false,
        include_riser: false,
        include_schedule: false,
        ..Default::default()
    }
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

/// Every point a page's paths go through (m, l, c, and the corners of re), and the grey
/// table boxes (re S in the table's grey) apart.
fn path_points(stream: &str) -> (Vec<(f64, f64)>, Vec<[f64; 4]>) {
    let (mut pts, mut grey_boxes) = (Vec::new(), Vec::new());
    let mut nums: Vec<f64> = Vec::new();
    let mut grey = false;
    for l in stream.lines() {
        if l.starts_with("BT ") {
            nums.clear();
            continue;
        }
        if l.ends_with(" RG") {
            grey = l == "0.700 0.730 0.780 RG";
        }
        let toks: Vec<&str> = l.split_whitespace().collect();
        for (k, t) in toks.iter().enumerate() {
            if let Ok(v) = t.parse::<f64>() {
                nums.push(v);
                continue;
            }
            let n = nums.len();
            match *t {
                "m" | "l" if n >= 2 => pts.push((nums[n - 2], nums[n - 1])),
                "c" if n >= 6 => pts.extend([(nums[n - 6], nums[n - 5]), (nums[n - 4], nums[n - 3]), (nums[n - 2], nums[n - 1])]),
                "re" if n >= 4 => {
                    let (x, y, w, h) = (nums[n - 4], nums[n - 3], nums[n - 2], nums[n - 1]);
                    pts.extend([(x, y), (x + w, y + h)]);
                    if grey && toks.get(k + 1) == Some(&"S") {
                        grey_boxes.push([x, y, x + w, y + h]);
                    }
                }
                _ => {}
            }
            nums.clear();
        }
    }
    (pts, grey_boxes)
}

/// `storeys` storeys with the room MECH and `units` units whose tags are `body` and
/// '-storey-unit' after it.
fn tagged(units: usize, storeys: usize, body: &str) -> Project {
    let mut p = Project::blank();
    p.levels = (0..storeys).map(|i| Level { name: format!("{}F", i + 1), elev: 4000.0 * i as f32, height: 4000.0 }).collect();
    for l in 0..storeys {
        p.add(l, Kind::Room { a: p2(0.0, 0.0), b: p2(40_000.0, 16_000.0), name: "MECH".into(), num: String::new() });
        for i in 0..units {
            let x = 1500.0 + 3800.0 * i as f32;
            p.add(l, Kind::Equip { p: p2(x, 1500.0), w: 1000.0, d: 600.0, h: 400.0, rot: 0.0, et: EquipType::Fcu, name: format!("{body}-{}-{}", l + 1, i + 1) });
        }
    }
    p
}

/// In the Hangul mode everything the detail and tag sheets draw (outlines, lines, boxes,
/// and their text) stays inside the frame, the table's boxes inside the drawing area;
/// whether the result notes tell of cut tags.
fn check_hangul(p: &Project) -> bool {
    let out = export_pdf(p, &hangul());
    let pages = page_streams(&out.bytes);
    let sizes = media(&out.bytes);
    let frame = 10.0 * MM_TO_PT;
    let mut tables = 0;
    for (i, sh) in out.sheets.iter().enumerate() {
        if !matches!(sh.kind, SheetKind::MechDetail { .. } | SheetKind::MechTags { .. }) {
            continue;
        }
        let (pw, ph) = sizes[i];
        let da = drawing_area(pw, ph);
        let (pts, boxes) = path_points(&pages[i]);
        for (x, y) in pts {
            assert!(x >= frame - 0.5 && x <= pw - frame + 0.5 && y >= frame - 0.5 && y <= ph - frame + 0.5, "{}: a path at {x:.1},{y:.1} off the frame", sh.title);
        }
        for b in &boxes {
            tables += 1;
            assert!(b[0] >= da[0] - 0.01 && b[2] <= da[2] + 0.01 && b[1] >= da[1] - 0.01 && b[3] <= da[3] + 0.01, "{}: cell {b:?} off the drawing area {da:?}", sh.title);
        }
        for (font, size, x, y, t) in tj(&pages[i]) {
            let w = text_w(&t, size, &font, PdfTextMode::VectorHangulOutline);
            assert!(x >= frame && x + w <= pw - frame && y >= frame && y + size <= ph - frame, "{}: '{t}' off the frame", sh.title);
        }
    }
    assert!(tables > 0, "no table drawn");
    out.notes.iter().any(|n| n.contains("층별 태그 표의 글"))
}

/// The reviewer's M1: a Hangul tag of 200 characters (about 0.93 em each in NanumGothic)
/// and one of 180 are wider than the A3 drawing: cut, inside the frame, and told; one of
/// 120 (725 pt) fits whole.
#[test]
fn fix4_hangul_long_tags_are_cut_to_the_paper() {
    let body = |n: usize| "송풍기공조기".chars().cycle().take(n).collect::<String>();
    assert!(check_hangul(&tagged(2, 3, &body(200))), "200: no note");
    assert!(check_hangul(&tagged(2, 3, &body(180))), "180: no note");
    assert!(!check_hangul(&tagged(2, 3, &body(120))), "120: cut");
}

/// Hangul and ASCII mixed (AHU- and 160 Hangul characters, then 40 ASCII): measured as
/// drawn, the whole text in outlines.
#[test]
fn fix4_mixed_hangul_and_ascii_tag() {
    let body = format!("AHU-{}-{}", "공조기".chars().cycle().take(160).collect::<String>(), "X".repeat(40));
    assert!(check_hangul(&tagged(2, 3, &body)));
}

/// The cut itself: measured with the font (a Hangul character is wider than Courier's
/// 0.6 em), the start and the end kept, no wider than the room given.
#[test]
fn fix4_cut_cell_keeps_both_ends_within_the_width() {
    let t = format!("{}-2-1", "송풍기".repeat(60));
    let (c, cut) = cut_cell(&t, TAG_SIZE, 600.0, PdfTextMode::VectorHangulOutline);
    assert!(cut);
    assert!(text_w(&c, TAG_SIZE, "F2", PdfTextMode::VectorHangulOutline) + TAG_PAD <= 600.0);
    let (head, tail) = c.split_once("...").unwrap();
    assert!(t.starts_with(head) && t.ends_with(tail) && tail.ends_with("-2-1") && head.starts_with("송풍기"), "{c}");
    assert!(head.chars().count() >= tail.chars().count() && head.chars().count() <= tail.chars().count() + 1, "{c}");
    // the most that fits: one more character would not
    let n = head.chars().count() + tail.chars().count();
    let chars: Vec<char> = t.chars().collect();
    let h = (n + 1).div_ceil(2);
    let more: String = chars[..h].iter().chain(['.', '.', '.'].iter()).chain(chars[chars.len() - (n + 1 - h)..].iter()).collect();
    assert!(text_w(&more, TAG_SIZE, "F2", PdfTextMode::VectorHangulOutline) + TAG_PAD > 600.0, "{c}");
    // 180 Hangul characters at 6.5 pt are wider than 180 x 0.6 em (the old count)
    let long = "송풍기".repeat(60);
    assert!(text_w(&long, TAG_SIZE, "F2", PdfTextMode::VectorHangulOutline) > 180.0 * 0.6 * TAG_SIZE * 1.4);
    // fits: as it is
    assert_eq!(cut_cell("AHU-1", TAG_SIZE, 600.0, PdfTextMode::Base14Ascii), ("AHU-1".to_string(), false));
}

/// The reviewer's N4: tags of 300 characters that differ only at their end ('-1-1',
/// '-2-1'): cut in the middle, every cell of the table still its own.
#[test]
fn fix4_tags_alike_but_at_the_end_stay_apart() {
    let p = tagged(3, 3, &"ABCDEFGHIJ".repeat(30));
    let opts = PdfPlotExtOptions { text_mode: PdfTextMode::Base14Ascii, ..hangul() };
    let out = export_pdf(&p, &opts);
    let pages = page_streams(&out.bytes);
    let mut cells: Vec<String> = Vec::new();
    for (i, sh) in out.sheets.iter().enumerate() {
        if matches!(sh.kind, SheetKind::MechDetail { .. } | SheetKind::MechTags { .. }) {
            cells.extend(tj(&pages[i]).into_iter().filter(|t| t.0 == "F2" && t.4.contains("...") && t.4.starts_with("ABC")).map(|t| t.4));
        }
    }
    assert_eq!(cells.len(), 9, "{cells:?}");
    let mut seen = cells.clone();
    seen.sort();
    seen.dedup();
    assert_eq!(seen.len(), 9, "{cells:?}");
    for l in 1..=3 {
        for i in 1..=3 {
            assert!(cells.iter().any(|c| c.ends_with(&format!("-{l}-{i}"))), "-{l}-{i}: {cells:?}");
        }
    }
    assert!(out.notes.iter().any(|n| n.contains("글 9개")), "{:?}", out.notes);
}

/// The reviewer's N1: a number whose leader upward would pass over another number goes
/// elsewhere (below); a label after it does not go over the leader.
#[test]
fn fix4_leader_keeps_off_other_numbers() {
    let mut placer = LabelPlacer::new([0.0, 0.0, 200.0, 200.0]);
    placer.mark((100.0, 100.0));
    // another number's box in the way up, clear of the ring's box above
    placer.reserve([98.0, 102.5, 102.0, 103.5]);
    let mut s = PdfStream::new();
    let l = Label { text: "B123".into(), font: "F1", size: 5.5, rgb: (0.55, 0.10, 0.45), cands: Vec::new() };
    assert!(placer.put_far(&mut s, &l, (100.0, 100.0), 123, (0.0, 0.0), PdfTextMode::Base14Ascii));
    let line: Vec<f64> = s.buf.lines().find_map(|l| l.strip_suffix(" l S")).unwrap().split_whitespace().filter(|x| *x != "m").map(|x| x.parse().unwrap()).collect();
    assert!(line[3] < 100.0, "the leader goes up over the other number: {line:?}");
    assert!(!seg_through_box((line[0], line[1]), (line[2], line[3]), &[98.0, 102.5, 102.0, 103.5]));
    // a label whose only place lies across the leader is not put there
    let (mx, my) = ((line[0] + line[2]) * 0.5, (line[1] + line[3]) * 0.5);
    let w = text_w("DUCT", 5.5, "F1", PdfTextMode::Base14Ascii);
    let across = Label { text: "DUCT".into(), font: "F1", size: 5.5, rgb: (0.0, 0.0, 0.0), cands: vec![(mx - w * 0.5, my - 1.5)] };
    assert!(!placer.put(&mut s, &across, PdfTextMode::Base14Ascii));
}

/// Segment tests by hand.
#[test]
fn fix4_segment_tests() {
    let r = [0.0, 0.0, 10.0, 10.0];
    assert!(seg_through_box((-5.0, 5.0), (15.0, 5.0), &r));
    assert!(seg_through_box((5.0, -5.0), (5.0, 1.0), &r));
    assert!(!seg_through_box((-5.0, 5.0), (-1.0, 5.0), &r));
    assert!(!seg_through_box((-5.0, -5.0), (20.0, -1.0), &r));
    assert!(seg_through_box((-1.0, 9.0), (1.0, 11.0), &r));
    assert!(segs_cross((0.0, 0.0), (10.0, 10.0), (0.0, 10.0), (10.0, 0.0)));
    assert!(!segs_cross((0.0, 0.0), (10.0, 0.0), (0.0, 1.0), (10.0, 1.0)));
    assert!(!segs_cross((0.0, 0.0), (5.0, 5.0), (5.0, 5.0), (10.0, 0.0)));
}

/// No label (nor its white back) goes over a leader drawn already; a leader does not
/// cross one.
#[test]
fn fix4_labels_and_leaders_keep_off_leaders() {
    let mut placer = LabelPlacer::new([0.0, 0.0, 200.0, 200.0]);
    placer.leaders.push([(50.0, 50.0), (50.0, 80.0)]);
    let mut s = PdfStream::new();
    let w = text_w("DUCT", 5.5, "F1", PdfTextMode::Base14Ascii);
    let across = Label { text: "DUCT".into(), font: "F1", size: 5.5, rgb: (0.0, 0.0, 0.0), cands: vec![(50.0 - w * 0.5, 65.0)] };
    assert!(!placer.put(&mut s, &across, PdfTextMode::Base14Ascii));
    // its white back would reach the leader 0.5 pt off: not there either
    let near = Label { text: "DUCT".into(), font: "F1", size: 5.5, rgb: (0.0, 0.0, 0.0), cands: vec![(50.5, 65.0)] };
    assert!(!placer.put(&mut s, &near, PdfTextMode::Base14Ascii));
    let clear = Label { text: "DUCT".into(), font: "F1", size: 5.5, rgb: (0.0, 0.0, 0.0), cands: vec![(52.0, 65.0)] };
    assert!(placer.put(&mut s, &clear, PdfTextMode::Base14Ascii));
    // a leader from (100, 100) up to a box above crosses the one drawn across at 103
    placer.leaders.push([(95.0, 103.0), (105.0, 103.0)]);
    assert!(placer.leader_hits((100.0, 100.0), &[95.0, 105.25, 105.0, 110.0]));
    assert!(!placer.leader_hits((100.0, 100.0), &[95.0, 90.0, 105.0, 94.75]));
}

/// 5B-2 review 4, L1: when every place on a ring leaves its leader over another number,
/// the next ring's free place is taken, not the first ring's least bad one; when every
/// ring's leader crosses, the number still goes on with its leader (not on the list).
#[test]
fn fix4_leader_takes_next_ring_when_a_ring_is_all_crossed() {
    let l = Label { text: "B123".into(), font: "F1", size: 5.5, rgb: (0.55, 0.10, 0.45), cands: Vec::new() };
    let mut placer = LabelPlacer::new([0.0, 0.0, 200.0, 200.0]);
    placer.mark((100.0, 100.0));
    // on the ring 8 pt out only the places up and down are clear and long enough (their
    // leaders run straight up or down from the mark); a number's box on each leader
    let (up, down) = ([99.5, 102.5, 100.5, 103.5], [99.5, 96.5, 100.5, 97.5]);
    placer.reserve(up);
    placer.reserve(down);
    let mut s = PdfStream::new();
    assert!(placer.put_far(&mut s, &l, (100.0, 100.0), 123, (0.0, 0.0), PdfTextMode::Base14Ascii));
    let line: Vec<f64> = s.buf.lines().find_map(|l| l.strip_suffix(" l S")).unwrap().split_whitespace().filter(|x| *x != "m").map(|x| x.parse().unwrap()).collect();
    // ring 14 to the right: the box's left edge at 100 + 14 - w / 2, the leader level
    let w = text_w("B123", 5.5, "F1", PdfTextMode::Base14Ascii);
    assert!((line[2] - (114.0 - w * 0.5)).abs() < 0.01 && (line[3] - 100.0).abs() < 0.01, "not the next ring's free place: {line:?}");
    assert!(!seg_through_box((line[0], line[1]), (line[2], line[3]), &up) && !seg_through_box((line[0], line[1]), (line[2], line[3]), &down));
    assert!(placer.lost.is_empty() && placer.led == 1);
    // a closed frame of numbers round the mark: every leader crosses; the least bad is used
    let mut boxed = LabelPlacer::new([0.0, 0.0, 200.0, 200.0]);
    boxed.mark((100.0, 100.0));
    for b in [[96.0, 103.0, 104.0, 104.0], [96.0, 96.0, 104.0, 97.0], [96.0, 96.0, 97.0, 104.0], [103.0, 96.0, 104.0, 104.0]] {
        boxed.reserve(b);
    }
    assert!(boxed.put_far(&mut PdfStream::new(), &l, (100.0, 100.0), 123, (0.0, 0.0), PdfTextMode::Base14Ascii) && boxed.led == 1 && boxed.lost.is_empty());
}
