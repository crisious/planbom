//! The window about linked Navisworks models: the tree of a model, its quantities, turning its
//! elements into editable ones, and where and how it is shown. The properties palette for a
//! clicked element is here too.

use crate::app::App;
use crate::aibom::icon_button;
use crate::i18n::{is_english, t};
use crate::icons::{self, Icon};
use crate::cadqty::CadQty;
use crate::model::Level;
use crate::nwd::{Fx, NONE, PV};
use crate::nwimport::{made_by, size_of, warnings};
use crate::nwlink::{Kind, Loaded, NwLink, Scene, Src};
use crate::nwqty::{self, Row, Unit};
use crate::nwview::Pick;
use crate::panels::{group_header, row, value_text};
use crate::theme;
use crate::underlay::{thousands, unit_label, UNITS};
use eframe::egui::{self, pos2, vec2, Align2, Color32, Rect, RichText, Sense, Shape, Stroke, UiBuilder};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::sync::Arc;

const TREE: usize = 0;
const QTY: usize = 1;
const BUILD: usize = 2;
const LINK: usize = 3;

const GOOD: Color32 = Color32::from_rgb(0x1E, 0x7A, 0x3A);
const BAD: Color32 = Color32::from_rgb(0xB0, 0x20, 0x20);

/// State of the window.
#[derive(Default)]
pub struct NwUi {
    pub open: bool,
    pub tab: usize,
    /// Number of the link it is about
    pub which: usize,

    pub search: String,
    /// Elements that fit the search, and what they were searched for
    found: Vec<u32>,
    found_for: u64,
    /// Lines of the tree that are open, of the file with this number
    opened: HashSet<u32>,
    tree_of: usize,
    lines: Vec<(u32, u16)>,
    /// The line that was clicked
    line: Option<u32>,
    /// A node to scroll to
    reveal: Option<u32>,

    kind: Option<Kind>,
    pub find: String,
    by_level: bool,
    shown_only: bool,
    rows: Vec<Row>,
    rows_for: u64,
    /// Units chosen for rows that are not in the BOM
    units: HashMap<String, Unit>,
    /// The row that was clicked, and its level when they are listed by level
    pick: Option<(String, Option<usize>)>,
    /// Bring it into sight
    seek: bool,
    pub item: String,
    pub spec: String,
    at: usize,

    /// Kinds that are not to be built
    off: HashSet<Kind>,
    only_sel: bool,

    /// Closed groups of the properties palette
    shut: HashSet<String>,
    pub msg: String,
}

enum Act {
    Import,
    Which(usize),
    /// Select elements, and add them to the selection
    Select(Vec<u32>, bool),
    Zoom(u32),
    ShowNode(u32, bool),
    Only,
    Hide,
    ShowAgain,
    /// Put rows into the BOM or take them out
    Tick(Vec<usize>, bool),
    Unit(usize, Unit),
    Rename(usize),
    Goto(usize),
    /// Count the elements that are in the model twice twice too
    Twins(bool),
    Csv,
    Bom,
    Build,
    Fit,
    Reload,
    Pick,
    Remove,
}

pub fn kind_icon(k: Kind) -> Icon {
    match k {
        Kind::Duct | Kind::DuctFitting | Kind::DuctAccessory | Kind::Insulation => Icon::Duct,
        Kind::Terminal => Icon::Terminal,
        Kind::Pipe | Kind::PipeFitting | Kind::PipeAccessory | Kind::Plumbing => Icon::Pipe,
        Kind::Sprinkler => Icon::Sprinkler,
        Kind::Tray | Kind::TrayFitting | Kind::Conduit | Kind::ConduitFitting => Icon::Tray,
        Kind::Equip => Icon::Equip,
        Kind::Panel | Kind::Device => Icon::Panel,
        Kind::Light => Icon::Light,
        Kind::Wall => Icon::Wall,
        Kind::Curtain | Kind::Window => Icon::Window,
        Kind::Door => Icon::Door,
        Kind::Column | Kind::Beam => Icon::Column,
        Kind::Plate | Kind::Foundation | Kind::Floor | Kind::Ceiling | Kind::Roof | Kind::Stair => Icon::Level,
        Kind::Bolt => Icon::Part,
        Kind::Rebar | Kind::Helper => Icon::Grid,
        Kind::Room => Icon::Room,
        Kind::Site => Icon::Plan,
        Kind::Furniture | Kind::Other => Icon::Part,
    }
}

/// "3,600 mm", "12.5 mm"
fn mm_text(v: f64) -> String {
    let v = (v * 10.0).round() / 10.0 + 0.0;
    let whole = v.abs().trunc();
    let tail = ((v.abs() - whole) * 10.0).round() as i64;
    let mut s = format!("{}{}", if v < 0.0 { "-" } else { "" }, thousands(whole as usize));
    if tail > 0 {
        s += &format!(".{tail}");
    }
    s + " mm"
}

/// A number without zeros at its end.
fn plain(v: f64, digits: usize) -> String {
    let s = format!("{:.digits$}", v + 0.0);
    if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.').to_string() } else { s }
}

/// Day and time of a number of seconds since 1970.
fn day_text(secs: i64) -> String {
    let (day, s) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    let z = day + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + (m <= 2) as i64;
    format!("{y}-{m:02}-{d:02} {:02}:{:02}", s / 3600, s % 3600 / 60)
}

/// A property as it is shown. `mm`: millimetres of the file's unit.
fn show_value(f: &Loaded, v: PV, mm: f64) -> String {
    match v {
        PV::None => String::new(),
        PV::Num(v) => plain(v, 3),
        PV::Len(v) => mm_text(v * mm),
        PV::Angle(v) => format!("{}°", plain(v.to_degrees(), 2)),
        PV::Area(v) => format!("{} m²", plain(v * mm * mm / 1e6, 3)),
        PV::Vol(v) => format!("{} m³", plain(v * mm * mm * mm / 1e9, 4)),
        PV::Int(v) => v.to_string(),
        PV::Bool(v) => if v { t("예", "Yes") } else { t("아니요", "No") }.to_string(),
        PV::Time(v) => day_text(v),
        PV::Str(s) => f.text(s).to_string(),
    }
}

/// Number of the element a node stands for.
fn item_at(f: &Loaded, node: u32) -> Option<usize> {
    f.info.items.binary_search_by_key(&node, |i| i.node).ok()
}

/// Lines of the tree: nodes and how deep they are. It ends at the elements.
fn tree_lines(f: &Loaded, opened: &HashSet<u32>) -> Vec<(u32, u16)> {
    let mut out = vec![];
    let mut todo: Vec<(u32, u16)> = f.m.children(0).map(|c| (c, 0)).collect();
    todo.reverse();
    while let Some((n, d)) = todo.pop() {
        if f.items_in(n).is_empty() {
            continue; // nothing to see in there
        }
        out.push((n, d));
        if opened.contains(&n) && item_at(f, n).is_none() {
            let at = todo.len();
            todo.extend(f.m.children(n).map(|c| (c, d + 1)));
            todo[at..].reverse();
        }
    }
    out
}

/// What a line of the tree says.
fn line_name(f: &Loaded, n: u32) -> String {
    let x = &f.m.nodes[n as usize];
    let s = f.text(x.name).trim();
    if !s.is_empty() {
        // a file says where it once was
        return if x.tag == 32 { s.rsplit(['/', '\\']).next().unwrap_or(s).to_string() } else { s.to_string() };
    }
    if let Some(i) = item_at(f, n) {
        return f.label(i);
    }
    let s = f.m.book.shown(x.kind);
    if s.is_empty() { t("(이름 없음)", "(no name)").to_string() } else { s.to_string() }
}

/// Elements with all these words in their name, size, level, system, mark or number.
fn search(f: &Loaded, q: &str) -> Vec<u32> {
    let words: Vec<String> = q.to_lowercase().split_whitespace().map(|s| s.to_string()).collect();
    if words.is_empty() {
        return vec![];
    }
    // every text once
    let mut has: HashMap<u32, u32> = HashMap::new();
    let mut of = |s: u32| *has.entry(s).or_insert_with(|| {
        let l = f.text(s).to_lowercase();
        words.iter().enumerate().fold(0, |m, (i, w)| m | (l.contains(w.as_str()) as u32) << i.min(31))
    });
    let kinds: HashMap<Kind, u32> = f.info.kinds.keys().map(|k| (*k, words.iter().enumerate().fold(0, |m, (i, w)| m | (k.name().to_lowercase().contains(w.as_str()) as u32) << i.min(31)))).collect();
    let all = if words.len() >= 32 { u32::MAX } else { (1 << words.len()) - 1 };
    let mut out = vec![];
    for (i, it) in f.info.items.iter().enumerate() {
        let mut m = kinds[&it.kind];
        for s in [it.category, it.family, it.typ, it.size, it.level, it.system, it.mark, f.m.nodes[it.node as usize].name] {
            m |= of(s);
        }
        if it.id != 0 && m != all {
            let id = it.id.to_string();
            for (k, w) in words.iter().enumerate() {
                m |= ((*w == id) as u32) << k.min(31);
            }
        }
        if m == all {
            out.push(i as u32);
        }
    }
    out
}

/// A tick box drawn by hand, for lists with fixed lines.
fn tick(ui: &mut egui::Ui, c: egui::Pos2, id: egui::Id, on: bool, clear: bool) -> egui::Response {
    let r = Rect::from_center_size(c, vec2(13.0, 13.0));
    let resp = ui.interact(r.expand(3.5), id, Sense::click());
    let p = ui.painter();
    let line = if clear { Color32::from_rgb(0x6A, 0x74, 0x82) } else { theme::GRID_LINE };
    p.rect(r, 2.0, if resp.hovered() { theme::BTN_HOVER } else { Color32::WHITE }, Stroke::new(1.0, line), egui::StrokeKind::Inside);
    if on {
        let col = if clear { theme::FILE_TAB } else { theme::TEXT_DIM };
        p.add(Shape::line(vec![r.min + vec2(3.0, 6.5), r.min + vec2(5.6, 9.4), r.min + vec2(10.2, 3.6)], Stroke::new(1.8, col)));
    }
    resp
}

/// Text that ends in "…" when it is wider than its cell (the full text is in the row's hover note).
fn clipped(p: &egui::Painter, r: Rect, s: &str, font: egui::FontId, col: Color32) {
    let mut job = egui::text::LayoutJob::simple_singleline(s.to_owned(), font, col);
    job.wrap = egui::text::TextWrapping::truncate_at_width(r.width().max(1.0));
    let g = p.layout_job(job);
    let at = pos2(r.left(), r.center().y - g.size().y / 2.0);
    p.with_clip_rect(r.intersect(p.clip_rect())).galley(at, g, col);
}

/// Everything the tabs show of one link.
struct View<'a> {
    which: usize,
    s: &'a Arc<Scene>,
    levels: &'a [Level],
    sel: &'a BTreeSet<Pick>,
    /// What is in the BOM, for the rows it belongs to
    saved: HashMap<&'a str, Vec<&'a CadQty>>,
    n_saved: usize,
    away: bool,
}

impl View<'_> {
    /// How a row is listed in the BOM, if it is.
    fn mine(&self, r: &Row) -> Option<&CadQty> {
        self.saved.get(r.key.as_str())?.iter().find(|q| r.level.map_or(true, |l| l == q.level)).copied()
    }
}

type Marks = Vec<(&'static str, Rect)>;

fn tree_tab(ui: &mut egui::Ui, st: &mut NwUi, v: &View, act: &mut Option<Act>, marks: &mut Marks) {
    let f = &v.s.file;
    ui.horizontal(|ui| {
        let r = ui.add(egui::TextEdit::singleline(&mut st.search).hint_text(t("이름·종류·규격·레벨·시스템·ID로 찾기", "Find by name, kind, size, level, system, id")).desired_width(290.0));
        marks.push(("nwd_search", r.rect));
        if !st.search.is_empty() && ui.small_button(t("지우기", "Clear")).clicked() {
            st.search.clear();
        }
        if st.search.trim().is_empty() && ui.small_button(t("모두 접기", "Close all")).clicked() {
            st.opened.clear();
            st.lines.clear();
        }
    });
    let q = st.search.trim().to_string();
    let file = Arc::as_ptr(f) as usize;
    if st.tree_of != file {
        st.tree_of = file;
        st.opened.clear();
        st.lines.clear();
        st.line = None;
        // open the way down to the first place where there is something to choose
        let mut n = 0;
        loop {
            let mut c = f.m.children(n).filter(|c| !f.items_in(*c).is_empty());
            let (Some(one), None) = (c.next(), c.next()) else { break };
            if item_at(f, one).is_some() || !st.opened.insert(one) {
                break;
            }
            n = one;
        }
    }
    if let Some(n) = st.reveal {
        let mut up = f.m.nodes.get(n as usize).map_or(0, |x| x.parent);
        while up != 0 && up != crate::nwd::NONE {
            if st.opened.insert(up) {
                st.lines.clear();
            }
            up = f.m.nodes[up as usize].parent;
        }
        st.line = Some(n);
    }
    if st.lines.is_empty() {
        st.lines = tree_lines(f, &st.opened);
    }
    let flat = !q.is_empty();
    if flat {
        let mut h = Fx::default();
        (file, &q, is_english()).hash(&mut h);
        let key = h.finish();
        if st.found_for != key {
            st.found_for = key;
            st.found = search(f, &q);
        }
        ui.horizontal(|ui| {
            let n = st.found.len();
            ui.label(RichText::new(if is_english() { format!("{} elements found", thousands(n)) } else { format!("부재 {}개를 찾았습니다", thousands(n)) }).color(theme::TEXT_DIM));
            let r = ui.add_enabled(n > 0, egui::Button::new(t("모두 선택", "Select all")).small());
            marks.push(("nwd_select_found", r.rect));
            if r.clicked() {
                *act = Some(Act::Select(st.found.clone(), false));
            }
        });
    }
    let n = if flat { st.found.len() } else { st.lines.len() };
    const H: f32 = 21.0;
    let height = (ui.available_height() - 66.0).max(120.0);
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        let mut area = egui::ScrollArea::vertical().id_salt(("nwd_tree", flat)).max_height(height).auto_shrink([false, false]);
        if let Some(k) = st.reveal.take().filter(|_| !flat).and_then(|r| st.lines.iter().position(|l| l.0 == r)) {
            area = area.vertical_scroll_offset((k as f32 * H - height * 0.4).max(0.0));
        }
        area.show_rows(ui, H, n, |ui, range| {
            for k in range {
                let (node, depth) = if flat { (f.info.items[st.found[k] as usize].node, 0) } else { st.lines[k] };
                let item = item_at(f, node);
                let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), H), Sense::click());
                if k == 0 {
                    marks.push(("nwd_line0", r));
                }
                let picked = st.line == Some(node) || item.is_some_and(|i| v.sel.contains(&(v.which, i as u32)));
                if picked {
                    ui.painter().rect_filled(r, 2.0, theme::BTN_ACTIVE);
                } else if resp.hovered() {
                    ui.painter().rect_filled(r, 2.0, theme::BTN_HOVER);
                }
                let mut x = r.left() + 6.0 + depth as f32 * 14.0;
                let y = r.center().y;
                if item.is_none() {
                    let open = st.opened.contains(&node);
                    let c = pos2(x + 4.0, y);
                    let tri = if open { vec![c + vec2(-4.0, -2.5), c + vec2(4.0, -2.5), c + vec2(0.0, 3.5)] } else { vec![c + vec2(-2.5, -4.0), c + vec2(3.5, 0.0), c + vec2(-2.5, 4.0)] };
                    ui.painter().add(Shape::convex_polygon(tri, theme::TEXT_DIM, Stroke::NONE));
                    if ui.interact(Rect::from_center_size(c, vec2(18.0, H)), resp.id.with("open"), Sense::click()).clicked() || resp.double_clicked() {
                        if open { st.opened.remove(&node) } else { st.opened.insert(node) };
                        st.lines.clear();
                    }
                } else if resp.double_clicked() {
                    *act = item.map(|i| Act::Zoom(i as u32));
                }
                x += 18.0;
                // a line below one that is off can't be seen either
                let up = f.m.nodes[node as usize].parent;
                let above = up != crate::nwd::NONE && v.s.is_off(up);
                let on = !v.s.is_off(node);
                let b = tick(ui, pos2(x + 2.0, y), resp.id.with("on"), on, !above).on_hover_text(t("이 부분을 3D와 평면에 표시", "Show this part in the views"));
                if b.clicked() {
                    *act = Some(Act::ShowNode(node, !on));
                }
                x += 13.0;
                let icon = match item {
                    Some(i) => kind_icon(f.info.items[i].kind),
                    None if f.m.nodes[node as usize].tag == 32 => Icon::NwdModel,
                    None => Icon::Browser,
                };
                icons::draw(ui.painter(), Rect::from_center_size(pos2(x + 7.0, y), vec2(14.0, 14.0)), icon, on);
                x += 19.0;
                let col = if on { theme::TEXT } else { theme::TEXT_DIM };
                let mut right = r.right() - 6.0;
                let (name, more) = match (flat, item) {
                    (true, Some(i)) => (f.label(i), f.text(f.info.items[i].level).to_string()),
                    (_, Some(i)) => (line_name(f, node), f.text(f.info.items[i].size).to_string()),
                    _ => (line_name(f, node), thousands(f.items_in(node).len())),
                };
                if !more.is_empty() {
                    let g = ui.painter().layout_no_wrap(more, theme::font(11.0), theme::TEXT_DIM);
                    right -= g.size().x;
                    let at = pos2(right, y - g.size().y * 0.5);
                    ui.painter().galley(at, g, theme::TEXT_DIM);
                }
                clipped(ui.painter(), Rect::from_min_max(pos2(x, r.top()), pos2(right - 6.0, r.bottom())), &name, theme::font(12.0), col);
                if resp.clicked() {
                    st.line = Some(node);
                    let add = ui.input(|i| i.modifiers.ctrl);
                    let items: Vec<u32> = f.items_in(node).map(|i| i as u32).filter(|i| v.s.shows(*i as usize)).collect();
                    *act = Some(Act::Select(items, add));
                }
            }
        });
        if n == 0 {
            ui.label(RichText::new(t("해당하는 부재가 없습니다.", "Nothing matches.")).color(theme::TEXT_DIM));
        }
    });
    ui.separator();
    let here: Vec<u32> = v.sel.iter().filter(|p| p.0 == v.which).map(|p| p.1).collect();
    ui.horizontal(|ui| {
        let some = !here.is_empty();
        ui.label(if is_english() { format!("{} selected", thousands(here.len())) } else { format!("{}개 선택", thousands(here.len())) });
        let r = ui.add_enabled(some, egui::Button::new(t("찾아가기", "Go to")));
        marks.push(("nwd_goto", r.rect));
        if r.clicked() {
            *act = here.first().map(|i| Act::Zoom(*i));
        }
        let r = ui.add_enabled(some, egui::Button::new(t("선택만 보기", "Show only these")));
        marks.push(("nwd_only", r.rect));
        if r.clicked() {
            *act = Some(Act::Only);
        }
        if ui.add_enabled(some, egui::Button::new(t("숨기기", "Hide"))).clicked() {
            *act = Some(Act::Hide);
        }
        let r = ui.add_enabled(v.away, egui::Button::new(t("모두 다시 보기", "Show all again")));
        marks.push(("nwd_again", r.rect));
        if r.clicked() {
            *act = Some(Act::ShowAgain);
        }
    });
    ui.label(RichText::new(t("줄을 누르면 3D와 평면에서 선택되고, 두 번 누르면 그 부재로 이동합니다.", "Click a line to select it in the views; double-click to go there.")).small().color(theme::TEXT_DIM));
}

/// The unit a row is counted in.
fn unit_of(st_units: &HashMap<String, Unit>, v: &View, r: &Row) -> Unit {
    v.mine(r).and_then(|q| Unit::of(&q.unit)).or_else(|| st_units.get(&r.key).copied()).filter(|u| *u == Unit::Ea || r.sum.get(*u) > 0.0).unwrap_or(r.unit())
}

fn quantity_text(q: f64, u: Unit) -> String {
    match u {
        Unit::Ea => thousands(q as usize),
        _ => {
            let s = format!("{q:.2}");
            let (a, b) = s.split_once('.').unwrap_or((&s, "00"));
            format!("{}.{b}", thousands(a.parse().unwrap_or(0)))
        }
    }
}

fn quantity_tab(ui: &mut egui::Ui, st: &mut NwUi, v: &View, act: &mut Option<Act>, marks: &mut Marks) {
    // count again when something it depends on changed
    let mut h = Fx::default();
    let l = &v.s.link;
    (Arc::as_ptr(&v.s.file) as usize, st.by_level, st.shown_only, l.unit_mm.to_bits(), l.offset[2].to_bits(), l.twins, v.s.built.len(), is_english()).hash(&mut h);
    v.s.built.iter().fold(0u64, |a, b| a.wrapping_add((*b as u64 + 1).wrapping_mul(0x9E37_79B9_7F4A_7C15))).hash(&mut h);
    if st.shown_only {
        v.s.serial.hash(&mut h);
    }
    for l in v.levels {
        (&l.name, l.elev.to_bits(), l.height.to_bits()).hash(&mut h);
    }
    let key = h.finish();
    if st.rows_for != key {
        st.rows_for = key;
        st.rows = nwqty::rows(v.s, v.levels, st.by_level, st.shown_only);
    }

    let mut kinds: Vec<(Kind, usize)> = vec![];
    for r in &st.rows {
        match kinds.last_mut() {
            Some(k) if k.0 == r.kind => k.1 += r.sum.n,
            _ => kinds.push((r.kind, r.sum.n)),
        }
    }
    if st.kind.is_some_and(|k| !kinds.iter().any(|x| x.0 == k)) {
        st.kind = None;
    }
    ui.horizontal(|ui| {
        let now = match st.kind {
            Some(k) => k.name().to_string(),
            None => t("모든 종류", "All kinds").to_string(),
        };
        let r = egui::ComboBox::from_id_salt("nwd_kind").selected_text(now).width(150.0).height(420.0).show_ui(ui, |ui| {
            let all: usize = kinds.iter().map(|k| k.1).sum();
            ui.selectable_value(&mut st.kind, None, format!("{}  ({})", t("모든 종류", "All kinds"), thousands(all)));
            for (k, n) in &kinds {
                ui.selectable_value(&mut st.kind, Some(*k), format!("{}  ({})", k.name(), thousands(*n)));
            }
        });
        marks.push(("nwd_kind", r.response.rect));
        let r = ui.add(egui::TextEdit::singleline(&mut st.find).hint_text(t("이름·규격 찾기", "Find name or size")).desired_width(130.0));
        marks.push(("nwd_find", r.rect));
        let r = ui.checkbox(&mut st.by_level, t("레벨별로", "By level"));
        marks.push(("nwd_by_level", r.rect));
        ui.checkbox(&mut st.shown_only, t("보이는 것만", "Only what is shown")).on_hover_text(t("숨긴 부재는 세지 않습니다", "Hidden elements are not counted"));
    });
    // the same thing twice at the same place: a model put in twice, steel from two programs
    let twins = v.s.file.twin_count();
    if twins > 0 {
        ui.horizontal(|ui| {
            let s = if is_english() {
                format!("{} elements are in the model twice at the same place and are counted once.", thousands(twins))
            } else {
                format!("같은 자리에 같은 부재가 한 번 더 들어 있는 {}개는 한 번만 셉니다.", thousands(twins))
            };
            ui.label(RichText::new(s).color(Color32::from_rgb(0x9A, 0x5A, 0x00)));
            let mut all = v.s.link.twins;
            let r = ui.checkbox(&mut all, t("모두 세기", "Count all")).on_hover_text(t(
                "같은 모델을 두 번 넣었거나, 같은 철골이 플랜트 모델과 철골 모델(IFC)에 함께 들어 있으면 같은 부재가 두 번 있게 됩니다. 이름과 크기·위치(5 mm까지)가 같은 것, 또는 플랜트 모델과 IFC에서 종류와 크기·위치가 같은 것을 겹친 부재로 봅니다.",
                "This happens when a model was put in twice, or the same steel is in the plant model and in the steel model (IFC). Elements with the same name, size and place (to 5 mm), or of the same kind, size and place in the plant model and in IFC, count as the same.",
            ));
            marks.push(("nwd_twins", r.rect));
            if r.changed() {
                *act = Some(Act::Twins(all));
            }
        });
    }
    let words: Vec<String> = st.find.to_lowercase().split_whitespace().map(|s| s.to_string()).collect();
    let list: Vec<usize> = (0..st.rows.len())
        .filter(|i| {
            let r = &st.rows[*i];
            st.kind.map_or(true, |k| k == r.kind)
                && (words.is_empty() || {
                    let s = format!("{} {} {} {}", r.kind.name(), r.title(), r.spec, r.level.and_then(|l| v.levels.get(l)).map_or("", |l| &l.name)).to_lowercase();
                    words.iter().all(|w| s.contains(w.as_str()))
                })
        })
        .collect();

    // columns from the right: unit, quantity, level, size; the name gets the rest
    let w = ui.available_width() - 12.0;
    let (x_unit, x_qty) = (w - 64.0, w - 64.0 - 78.0);
    let x_level = if st.by_level { x_qty - 82.0 } else { x_qty };
    let x_spec = x_level - 96.0;
    let head = Color32::from_rgb(0x1E, 0x3E, 0x70);
    let (hr, _) = ui.allocate_exact_size(vec2(w, 20.0), Sense::hover());
    let ticked = |r: &Row| v.mine(r).is_some();
    let all = !list.is_empty() && list.iter().all(|i| ticked(&st.rows[*i]));
    let r = tick(ui, pos2(hr.left() + 10.0, hr.center().y), egui::Id::new("nwd_tick_all"), all, true).on_hover_text(t("아래 목록을 모두 물량표(BOM)에 넣거나 뺍니다", "Put the whole list below into the BOM, or take it out"));
    marks.push(("nwd_tick_all", r.rect));
    if r.clicked() && !list.is_empty() {
        *act = Some(Act::Tick(list.clone(), !all));
    }
    for (x, s) in [(22.0, "BOM"), (56.0, t("이름 (시스템)", "Name (system)")), (x_spec, t("규격", "Size")), (x_level, if st.by_level { t("레벨", "Level") } else { "" }), (x_unit + 6.0, t("단위", "Unit"))] {
        ui.painter().text(pos2(hr.left() + x, hr.center().y), Align2::LEFT_CENTER, s, theme::bold_font(12.0), head);
    }
    ui.painter().text(pos2(hr.left() + x_unit - 6.0, hr.center().y), Align2::RIGHT_CENTER, t("수량", "Quantity"), theme::bold_font(12.0), head);
    ui.painter().line_segment([hr.left_bottom(), hr.right_bottom()], Stroke::new(1.0, theme::GRID_LINE));

    let mut picked = st.pick.as_ref().and_then(|p| list.iter().position(|i| st.rows[*i].key == p.0 && st.rows[*i].level == p.1));
    if picked.is_none() {
        st.pick = None;
    }
    let detail = if picked.is_some() { 122.0 } else { 58.0 };
    const H: f32 = 24.0;
    let height = (ui.available_height() - detail).max(110.0);
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        let mut area = egui::ScrollArea::vertical().id_salt("nwd_rows").max_height(height).auto_shrink([false, false]);
        if let (true, Some(k)) = (std::mem::take(&mut st.seek), picked) {
            area = area.vertical_scroll_offset((k as f32 * H - height * 0.4).max(0.0));
        }
        area.show_rows(ui, H, list.len(), |ui, range| {
            for k in range {
                let i = list[k];
                let row = &st.rows[i];
                let (r, resp) = ui.allocate_exact_size(vec2(w, H), Sense::click());
                let mine = v.mine(row);
                if picked == Some(k) {
                    ui.painter().rect_filled(r, 2.0, theme::BTN_ACTIVE);
                } else if resp.hovered() {
                    ui.painter().rect_filled(r, 2.0, theme::BTN_HOVER);
                } else if k % 2 == 1 {
                    ui.painter().rect_filled(r, 0.0, Color32::from_rgb(0xF6, 0xF7, 0xF9));
                }
                let b = tick(ui, pos2(r.left() + 10.0, r.center().y), resp.id.with("bom"), mine.is_some(), true).on_hover_text(t("켜면 물량표(BOM)에 들어갑니다", "Tick to list it in the BOM"));
                if b.clicked() {
                    *act = Some(Act::Tick(vec![i], mine.is_none()));
                }
                icons::draw(ui.painter(), Rect::from_center_size(pos2(r.left() + 36.0, r.center().y), vec2(17.0, 17.0)), kind_icon(row.kind), true);
                let cell = |a: f32, b: f32| Rect::from_min_max(pos2(r.left() + a, r.top()), pos2(r.left() + b - 6.0, r.bottom()));
                let title = mine.map_or_else(|| row.title(), |m| m.item.clone());
                let (cn, cs) = (cell(56.0, x_spec), cell(x_spec, x_level));
                clipped(ui.painter(), cn, &title, theme::font(12.0), theme::TEXT);
                clipped(ui.painter(), cs, mine.map_or(&row.spec, |m| &m.spec), theme::font(12.0), theme::TEXT);
                if let Some(l) = row.level.and_then(|l| v.levels.get(l)) {
                    clipped(ui.painter(), cell(x_level, x_qty), &l.name, theme::font(12.0), theme::TEXT_DIM);
                }
                let u = unit_of(&st.units, v, row);
                ui.painter().text(pos2(r.left() + x_unit - 6.0, r.center().y), Align2::RIGHT_CENTER, quantity_text(row.sum.get(u), u), theme::bold_font(12.0), theme::TEXT);
                let units = row.units();
                let ur = Rect::from_min_max(pos2(r.left() + x_unit, r.top() + 2.0), pos2(r.left() + x_unit + 60.0, r.bottom() - 2.0));
                if units.len() > 1 {
                    let mut c = ui.new_child(UiBuilder::new().max_rect(ur));
                    c.spacing_mut().interact_size.y = 18.0;
                    let mut pick = u;
                    let cb = egui::ComboBox::from_id_salt(resp.id.with("unit")).selected_text(u.name()).width(56.0).show_ui(&mut c, |ui| {
                        for x in units {
                            ui.selectable_value(&mut pick, x, format!("{}  ({})", x.name(), quantity_text(row.sum.get(x), x)));
                        }
                    });
                    if k == 0 {
                        marks.push(("nwd_unit0", cb.response.rect));
                    }
                    if pick != u {
                        *act = Some(Act::Unit(i, pick));
                    }
                } else {
                    ui.painter().text(pos2(ur.left() + 6.0, ur.center().y), Align2::LEFT_CENTER, u.name(), theme::font(12.0), theme::TEXT);
                }
                if k == 0 {
                    marks.push(("nwd_row0", cn));
                    marks.push(("nwd_tick0", b.rect));
                }
                if resp.on_hover_text(format!("{} · {} {}\n{title}  {}", row.kind.name(), thousands(row.sum.n), t("개", "pieces"), row.spec)).clicked() {
                    st.pick = Some((row.key.clone(), row.level));
                    picked = Some(k);
                    st.at = 0;
                    (st.item, st.spec) = mine.map_or_else(|| (row.title(), row.spec.clone()), |m| (m.item.clone(), m.spec.clone()));
                    *act = Some(Act::Select(row.items.clone(), false));
                }
            }
        });
        if list.is_empty() {
            ui.label(RichText::new(t("해당하는 항목이 없습니다.", "Nothing matches.")).color(theme::TEXT_DIM));
        }
    });
    ui.separator();
    if let Some(i) = picked.map(|k| list[k]) {
        let s = st.rows[i].sum;
        ui.horizontal(|ui| {
            ui.label(t("품목명", "Item"));
            let a = ui.add(egui::TextEdit::singleline(&mut st.item).desired_width(236.0));
            marks.push(("nwd_item", a.rect));
            ui.label(t("규격", "Size"));
            let b = ui.add(egui::TextEdit::singleline(&mut st.spec).desired_width(92.0));
            if a.changed() || b.changed() {
                *act = Some(Act::Rename(i));
            }
            let r = ui.button(t("찾아가기 →", "Go to →")).on_hover_text(t("누를 때마다 다음 부재로 이동합니다", "Goes to the next one each time"));
            marks.push(("nwd_next", r.rect));
            if r.clicked() {
                *act = Some(Act::Goto(i));
            }
        });
        let mut say = vec![format!("{} {}", thousands(s.n), t("개", "pieces"))];
        for u in [Unit::M, Unit::M2, Unit::M3] {
            if s.get(u) > 0.0 {
                say.push(format!("{} {}", quantity_text(s.get(u), u), u.name()));
            }
        }
        ui.label(RichText::new(say.join(" · ")).color(theme::TEXT_DIM));
    } else {
        ui.label(RichText::new(t("이름을 누르면 3D와 평면에 표시됩니다. BOM 칸을 켜면 물량표에 들어갑니다.", "Click a name to see it in the views. Tick BOM to list it in the bill of materials.")).color(theme::TEXT_DIM));
    }
    ui.horizontal(|ui| {
        if ui.button(format!("⬇ {}", t("CSV 내보내기", "Export CSV"))).clicked() {
            *act = Some(Act::Csv);
        }
        let r = icon_button(ui, Icon::Schedule, true, t("물량표(BOM) 열기", "Open the BOM"), false, vec2(0.0, 22.0));
        marks.push(("nwd_bom", r.rect));
        if r.clicked() {
            *act = Some(Act::Bom);
        }
        ui.label(RichText::new(format!("{} {}", t("BOM에 넣은 항목:", "In the BOM:"), v.n_saved)).color(theme::TEXT_DIM));
    });
}

fn build_tab(ui: &mut egui::Ui, st: &mut NwUi, v: &View, act: &mut Option<Act>, marks: &mut Marks) {
    ui.label(RichText::new(t("NWD 부재를 크기와 위치를 고칠 수 있는 이 프로그램의 요소로 바꿉니다. 덕트·배관은 피팅이 있던 자리에서 서로 이어집니다.", "Turns elements of the model into ones you can edit. Ducts and pipes are joined where the fittings were.")).color(theme::TEXT_DIM));
    ui.add_space(4.0);
    let here: HashSet<u32> = v.sel.iter().filter(|p| p.0 == v.which).map(|p| p.1).collect();
    if here.is_empty() {
        st.only_sel = false;
    }
    let label = if is_english() { format!("Only the {} selected elements", thousands(here.len())) } else { format!("선택한 부재 {}개만", thousands(here.len())) };
    let r = ui.add_enabled(!here.is_empty(), egui::Checkbox::new(&mut st.only_sel, label));
    marks.push(("nwd_only_sel", r.rect));
    let list = crate::nwbuild::offer(v.s, st.only_sel.then_some(&here));
    let mut any = false;
    egui::ScrollArea::vertical().id_salt("nwd_build").max_height((ui.available_height() - 92.0).max(120.0)).auto_shrink([false, true]).show(ui, |ui| {
        if list.is_empty() {
            ui.label(RichText::new(t("바꿀 수 있는 덕트·배관·벽 같은 부재가 없습니다.", "There are no ducts, pipes, walls or the like to turn.")).color(theme::TEXT_DIM));
        }
        for (k, n, done) in &list {
            ui.horizontal(|ui| {
                let some = n > done;
                let mut on = some && !st.off.contains(k);
                any |= on;
                let r = ui.add_enabled(some, egui::Checkbox::new(&mut on, ""));
                if *k == list[0].0 {
                    marks.push(("nwd_build0", r.rect));
                }
                if r.changed() {
                    if on { st.off.remove(k) } else { st.off.insert(*k) };
                }
                let (r, _) = ui.allocate_exact_size(vec2(18.0, 18.0), Sense::hover());
                icons::draw(ui.painter(), r, kind_icon(*k), some);
                ui.label(RichText::new(format!("{} {}", k.name(), thousands(*n))).strong());
                if *done > 0 {
                    ui.label(RichText::new(if is_english() { format!("{} already built", thousands(*done)) } else { format!("이미 만든 것 {}개", thousands(*done)) }).color(theme::TEXT_DIM));
                }
            });
        }
    });
    ui.separator();
    ui.horizontal(|ui| {
        let r = icon_button(ui, Icon::CadModel, any, t("모델로 만들기", "Build the model"), true, vec2(150.0, 30.0));
        marks.push(("nwd_build", r.rect));
        if r.clicked() {
            *act = Some(Act::Build);
        }
        if list.len() > 1 {
            if ui.small_button(t("모두 켜기", "All on")).clicked() {
                st.off.clear();
            }
            if ui.small_button(t("모두 끄기", "All off")).clicked() {
                st.off.extend(list.iter().map(|k| k.0));
            }
        }
    });
    ui.label(RichText::new(t("만든 부재는 NWD에서 사라지고 이 프로그램의 집계표에서 셉니다 (이중 집계 없음). Ctrl+Z로 되돌립니다.", "What was built no longer shows in the NWD and is counted in the schedules here, never twice. Ctrl+Z undoes it.")).small().color(theme::TEXT_DIM));
}

fn link_tab(ui: &mut egui::Ui, l: &mut NwLink, s: Option<&Arc<Scene>>, act: &mut Option<Act>, marks: &mut Marks) {
    if let Some(s) = s {
        let f = &s.file;
        let by = made_by(f);
        ui.label(RichText::new(format!("{}{} {} · {} {} · {}", if by.is_empty() { String::new() } else { format!("{by} · ") }, t("부재", "elements"), thousands(f.info.items.len()), t("삼각형", "triangles"), thousands(f.m.triangle_count()), size_of(f, l.unit_mm))).color(theme::TEXT_DIM));
        for w in warnings(f) {
            ui.label(RichText::new(w).color(Color32::from_rgb(0x9A, 0x5A, 0x00)));
        }
    }
    egui::ScrollArea::vertical().id_salt("nwd_link").max_height((ui.available_height() - 44.0).max(160.0)).auto_shrink([false, true]).show(ui, |ui| {
        egui::Grid::new("nwd_link_grid").num_columns(2).spacing([14.0, 7.0]).show(ui, |ui| {
            ui.label(t("표시", "Show"));
            ui.horizontal(|ui| {
                let r = ui.checkbox(&mut l.visible, t("모델 보이기", "The model"));
                marks.push(("nwd_visible", r.rect));
                ui.add_enabled(l.visible, egui::Checkbox::new(&mut l.plan, t("평면에도", "in plans too")));
            });
            ui.end_row();
            ui.label(t("평면 절단 높이", "Cut height of plans"));
            ui.horizontal(|ui| {
                ui.add(egui::DragValue::new(&mut l.cut).speed(10.0).range(100.0..=6000.0).max_decimals(0).suffix(" mm"));
                ui.label(RichText::new(t("바닥에서 이 높이로 벽·기둥을 자른 모습입니다", "above the floor: walls and columns are cut there")).color(theme::TEXT_DIM));
            });
            ui.end_row();
            ui.label(t("파일 단위", "File units"));
            egui::ComboBox::from_id_salt("nwd_link_unit").selected_text(unit_label(l.unit_mm)).width(110.0).show_ui(ui, |ui| {
                for (v, ko, en) in UNITS.iter().skip(1) {
                    ui.selectable_value(&mut l.unit_mm, *v, if is_english() { *en } else { *ko });
                }
            });
            ui.end_row();
            ui.label(t("위치", "Position"));
            ui.horizontal(|ui| {
                for (k, n) in ["X", "Y", "Z"].into_iter().enumerate() {
                    ui.label(n);
                    let r = ui.add(egui::DragValue::new(&mut l.offset[k]).speed(10.0).max_decimals(1));
                    marks.push((["nwd_x", "nwd_y", "nwd_z"][k], r.rect));
                }
                ui.label("mm");
            });
            ui.end_row();
            ui.label(t("회전", "Rotation"));
            ui.add(egui::DragValue::new(&mut l.rot_deg).speed(0.5).range(-360.0..=360.0).suffix("°"));
            ui.end_row();
            ui.label(t("색상", "Colours"));
            ui.checkbox(&mut l.systems, t("회색 덕트·배관을 시스템 색으로", "Grey ducts and pipes in the colour of their system"));
            ui.end_row();
            ui.label(t("중복", "Twice"));
            ui.checkbox(&mut l.replace, t("모델로 만든 부재는 NWD에서 숨기기", "Hide what was built in the project"));
            ui.end_row();
            if s.is_some_and(|s| !s.file.hidden_in_file().is_empty()) {
                ui.label("");
                ui.checkbox(&mut l.file_hidden, t("Navisworks에서 숨겨 둔 부재는 숨기기", "Keep hidden what was hidden in Navisworks"));
                ui.end_row();
            }
        });
        if let Some(s) = s {
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new(t("보이는 종류", "Kinds that are shown")).strong());
                if ui.small_button(t("모두", "All")).clicked() {
                    l.hidden.retain(|h| !h.starts_with("kind:"));
                }
            });
            egui::Grid::new("nwd_kinds").num_columns(3).spacing([16.0, 3.0]).show(ui, |ui| {
                for (i, (k, n)) in s.file.info.kinds.iter().enumerate() {
                    let mut on = !l.hides(*k);
                    let r = ui.checkbox(&mut on, format!("{} ({})", k.name(), thousands(*n)));
                    if i == 0 {
                        marks.push(("nwd_kind0", r.rect));
                    }
                    if r.changed() {
                        l.show_kind(*k, on);
                    }
                    if i % 3 == 2 {
                        ui.end_row();
                    }
                }
            });
            let parts = l.hidden.iter().filter(|h| !h.starts_with("kind:")).count();
            if parts > 0 {
                ui.horizontal(|ui| {
                    ui.label(if is_english() { format!("{parts} parts of the tree are off.") } else { format!("트리에서 꺼 둔 부분 {parts}곳이 있습니다.") });
                    if ui.small_button(t("모두 켜기", "All on")).clicked() {
                        l.hidden.retain(|h| h.starts_with("kind:"));
                    }
                });
            }
        }
    });
    ui.separator();
    ui.horizontal(|ui| {
        if ui.button(t("줌 맞춤", "Zoom to model")).clicked() {
            *act = Some(Act::Fit);
        }
        if !crate::platform::WEB && !l.path.starts_with(crate::underlay::BUILTIN) && ui.button(t("다시 불러오기", "Reload")).on_hover_text(&l.path).clicked() {
            *act = Some(Act::Reload);
        }
        if ui.button(t("파일 다시 선택", "Pick file again")).clicked() {
            *act = Some(Act::Pick);
        }
        let r = ui.button(t("링크 제거", "Remove link"));
        marks.push(("nwd_remove", r.rect));
        if r.clicked() {
            *act = Some(Act::Remove);
        }
    });
}

impl App {
    /// Open the window at one of its tabs.
    pub fn open_nwd(&mut self, tab: usize) {
        self.nwui.open = true;
        self.nwui.tab = tab.min(LINK);
        self.nwui.msg.clear();
    }

    /// Turn the window to another link.
    pub fn nwd_which(&mut self, i: usize) {
        if self.nwui.which != i {
            let (open, tab) = (self.nwui.open, self.nwui.tab);
            self.nwui = NwUi { open, tab, which: i, ..Default::default() };
        }
    }

    /// Select in the views what a row of the BOM counts in linked models, and show the row
    /// it comes from.
    pub fn nwd_from_bom(&mut self, price_key: &str) {
        let mut sel: BTreeSet<Pick> = BTreeSet::new();
        let mut first: Option<(usize, String, String, String)> = None;
        for (i, l) in self.proj.nwlinks.iter().enumerate() {
            let mine: Vec<&CadQty> = self.proj.cad_qty.iter().filter(|q| q.from == l.name && q.price_key() == price_key).collect();
            let Some(s) = self.nw.scene(i).filter(|_| !mine.is_empty()) else { continue };
            for r in nwqty::rows(s, &self.proj.levels, true, false) {
                let Some(q) = mine.iter().find(|q| r.level == Some(q.level) && nwqty::row_key(q).is_some_and(|k| k.0 == r.key)) else { continue };
                sel.extend(r.items.iter().map(|k| (i, *k)));
                first.get_or_insert_with(|| (i, r.key.clone(), q.item.clone(), q.spec.clone()));
            }
        }
        self.open_nwd(QTY);
        let Some((i, key, item, spec)) = first else { return };
        self.nwd_which(i);
        let st = &mut self.nwui;
        (st.kind, st.by_level, st.shown_only, st.at, st.seek) = (None, false, false, 0, true);
        st.find.clear();
        st.pick = Some((key, None));
        (st.item, st.spec) = (item, spec);
        self.sel.clear();
        self.status = format!("{} {}", thousands(sel.len()), t("개 NWD 부재가 선택되었습니다.", "NWD elements selected."));
        self.nwv.sel = sel;
    }

    pub fn nwd_window(&mut self, ctx: &egui::Context) {
        if !self.nwui.open {
            return;
        }
        self.nwui.which = self.nwui.which.min(self.proj.nwlinks.len().saturating_sub(1));
        let which = self.nwui.which;
        let names: Vec<String> = self.proj.nwlinks.iter().map(|l| l.name.clone()).collect();
        let scene = self.nw.scene(which).cloned();
        let trouble = match (&scene, self.proj.nwlinks.get(which)) {
            (None, Some(l)) => {
                let p = l.path.clone();
                Some(self.nw.file(&p).and_then(|r| r.err()))
            }
            _ => None,
        };
        let mut link = self.proj.nwlinks.get(which).cloned();
        let name = names.get(which).cloned().unwrap_or_default();
        let mut act: Option<Act> = None;
        let mut open = true;
        let mut marks: Marks = vec![];
        let screen = ctx.screen_rect();
        let at = self.beside_plan(656.0);
        let st = &mut self.nwui;
        let (cad_qty, sel, levels, away) = (&self.proj.cad_qty, &self.nwv.sel, &self.proj.levels, self.nw.hides_for_now());
        egui::Window::new(t("NWD 모델", "NWD Model")).id(egui::Id::new("nwd_win")).open(&mut open).default_pos(at).default_width(640.0).min_width(430.0).default_height((screen.height() - 330.0).clamp(300.0, 600.0)).show(ctx, |ui| {
            if names.is_empty() {
                ui.label(t("먼저 Navisworks 모델(NWD, NWC)을 가져오세요. 3D 뷰와 평면에 함께 보이고, 부재별 물량을 BOM에 넣거나 편집할 수 있는 요소로 바꿀 수 있습니다.", "Import a Navisworks model (NWD, NWC) first. It shows in the 3D view and the plans; its quantities can go into the BOM and its elements can become editable ones."));
                let r = icon_button(ui, Icon::LinkNwd, true, t("NWD 모델 가져오기...", "Import NWD model..."), true, vec2(0.0, 28.0));
                marks.push(("nwd_import_here", r.rect));
                if r.clicked() {
                    act = Some(Act::Import);
                }
                return;
            }
            ui.horizontal(|ui| {
                ui.label(t("모델", "Model"));
                egui::ComboBox::from_id_salt("nwd_which").selected_text(&name).width(290.0).show_ui(ui, |ui| {
                    for (i, n) in names.iter().enumerate() {
                        if ui.selectable_label(i == which, n).clicked() {
                            act = Some(Act::Which(i));
                        }
                    }
                });
                if icon_button(ui, Icon::LinkNwd, true, t("추가...", "Add..."), false, vec2(0.0, 22.0)).clicked() {
                    act = Some(Act::Import);
                }
            });
            ui.horizontal(|ui| {
                let tabs = [(TREE, t("모델 트리", "Model tree"), "nwd_tab0"), (QTY, t("물량", "Quantities"), "nwd_tab1"), (BUILD, t("모델로 만들기", "Build elements"), "nwd_tab2"), (LINK, t("링크 설정", "Link settings"), "nwd_tab3")];
                for (k, s, mark) in tabs {
                    let r = ui.selectable_label(st.tab == k, RichText::new(s).strong());
                    marks.push((mark, r.rect));
                    if r.clicked() {
                        st.tab = k;
                    }
                }
            });
            ui.separator();
            match &trouble {
                Some(None) => {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(t("파일을 읽고 있습니다...", "Reading the file..."));
                    });
                    return;
                }
                Some(Some(e)) => {
                    ui.label(RichText::new(e).color(BAD));
                }
                None => {}
            }
            match (&scene, st.tab) {
                (s, LINK) => {
                    if let Some(l) = &mut link {
                        link_tab(ui, l, s.as_ref(), &mut act, &mut marks);
                    }
                }
                (None, _) => {
                    if ui.button(t("파일 다시 선택...", "Pick file again...")).clicked() {
                        act = Some(Act::Pick);
                    }
                }
                (Some(s), tab) => {
                    let mut saved: HashMap<&str, Vec<&CadQty>> = HashMap::new();
                    for q in cad_qty.iter().filter(|q| q.from == name) {
                        if let Some((k, _)) = nwqty::row_key(q) {
                            saved.entry(k).or_default().push(q);
                        }
                    }
                    let v = View { which, s, levels, sel, n_saved: saved.len(), saved, away };
                    match tab {
                        TREE => tree_tab(ui, st, &v, &mut act, &mut marks),
                        QTY => quantity_tab(ui, st, &v, &mut act, &mut marks),
                        _ => build_tab(ui, st, &v, &mut act, &mut marks),
                    }
                }
            }
            if !st.msg.is_empty() {
                ui.label(RichText::new(&st.msg).color(GOOD));
            }
        });
        for (k, r) in marks {
            self.marks.insert(k, r);
        }
        if !open {
            self.nwui.open = false;
        }
        if let Some(l) = link {
            if self.proj.nwlinks.get(which).is_some_and(|o| *o != l) {
                let measured = self.proj.nwlinks[which].unit_mm != l.unit_mm || self.proj.nwlinks[which].offset[2] != l.offset[2];
                self.proj.nwlinks[which] = l;
                self.dirty = true;
                self.nw_prepare();
                if measured {
                    self.nw_qty_renew(which);
                }
            }
        }
        if let Some(a) = act {
            self.nwd_act(a, which, &name);
        }
    }

    fn nwd_act(&mut self, a: Act, which: usize, name: &str) {
        let pick = |i: u32| -> Pick { (which, i) };
        match a {
            Act::Import => self.link_nwd(),
            Act::Which(i) => self.nwd_which(i),
            Act::Select(items, add) => {
                if !add {
                    self.nwv.sel.clear();
                    self.sel.clear();
                }
                self.nwv.sel.extend(items.into_iter().map(pick));
            }
            Act::Zoom(i) => {
                self.nw_click(Some(pick(i)), Default::default());
                self.nw_zoom_to(pick(i));
            }
            Act::ShowNode(n, on) => {
                let Some(s) = self.nw.scene(which).cloned() else { return };
                let Some(l) = self.proj.nwlinks.get_mut(which) else { return };
                l.show_node(&s.file, n, on);
                self.dirty = true;
            }
            Act::Only => self.nw_hide_sel(true),
            Act::Hide => self.nw_hide_sel(false),
            Act::ShowAgain => self.nw.show_again(),
            Act::Tick(rows, on) => {
                let sets: Vec<(Row, Option<(Unit, String, String)>)> = rows
                    .into_iter()
                    .filter_map(|i| self.nwui.rows.get(i).cloned())
                    .map(|r| {
                        let to = on.then(|| {
                            let old = self.nw_saved(name, &r).first().map(|k| &self.proj.cad_qty[*k]);
                            match old {
                                Some(q) => (Unit::of(&q.unit).unwrap_or(r.unit()), q.item.clone(), q.spec.clone()),
                                None => (self.nwui.units.get(&r.key).copied().unwrap_or(r.unit()), r.title(), r.spec.clone()),
                            }
                        });
                        (r, to)
                    })
                    .collect();
                self.nw_qty_set(name, sets);
            }
            Act::Unit(i, u) => {
                let Some(r) = self.nwui.rows.get(i).cloned() else { return };
                self.nwui.units.insert(r.key.clone(), u);
                if let Some(q) = self.nw_saved(name, &r).first().map(|k| self.proj.cad_qty[*k].clone()) {
                    self.nw_qty_set(name, vec![(r, Some((u, q.item, q.spec)))]);
                }
            }
            Act::Rename(i) => {
                // naming something puts it into the BOM
                let Some(r) = self.nwui.rows.get(i).cloned() else { return };
                let old = self.nw_saved(name, &r).first().and_then(|k| Unit::of(&self.proj.cad_qty[*k].unit));
                let u = old.or_else(|| self.nwui.units.get(&r.key).copied()).unwrap_or(r.unit());
                let item = self.nwui.item.trim();
                let item = if item.is_empty() { r.title() } else { item.to_string() };
                let spec = self.nwui.spec.trim().to_string();
                self.nw_qty_set(name, vec![(r, Some((u, item, spec)))]);
            }
            Act::Goto(i) => {
                let Some(r) = self.nwui.rows.get(i) else { return };
                let Some(k) = r.items.get(self.nwui.at % r.items.len().max(1)).copied() else { return };
                self.nwui.at += 1;
                self.nw_zoom_to(pick(k));
            }
            Act::Twins(on) => {
                let Some(l) = self.proj.nwlinks.get_mut(which) else { return };
                l.twins = on;
                self.dirty = true;
                self.nw_prepare();
                self.nw_qty_renew(which);
            }
            Act::Csv => {
                let csv = nwqty::csv(&self.nwui.rows, &self.proj.levels);
                let stem = std::path::Path::new(name).file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
                self.save_file(t("CSV로 내보내기", "Export CSV"), &format!("{stem} - {}.csv", t("물량", "quantities")), ("CSV", &["csv"]), csv.as_bytes());
            }
            Act::Bom => self.schedule = Some(crate::schedule::Sched::Bom),
            Act::Build => self.nwd_build(which),
            Act::Fit => self.nwd_show(which, false),
            Act::Reload => {
                if let Some(p) = self.proj.nwlinks.get(which).map(|l| l.path.clone()) {
                    self.nw.forget(&p);
                    self.status = t("NWD 파일을 다시 읽습니다.", "Reading the NWD file again.").into();
                }
            }
            Act::Pick => self.pick_nwd_again(which),
            Act::Remove => self.nwd_remove(which),
        }
    }

    /// Take a linked model out of the project, with its quantities.
    pub fn nwd_remove(&mut self, i: usize) {
        let Some(l) = self.proj.nwlinks.get(i).cloned() else { return };
        let n = self.proj.cad_qty.iter().filter(|q| q.from == l.name && q.key.starts_with(nwqty::NWD)).count();
        let ask = if is_english() {
            format!("Remove '{}' from the project?{}", l.name, if n > 0 { " Its quantities leave the BOM too." } else { "" })
        } else {
            format!("'{}' 링크를 프로젝트에서 제거할까요?{}", l.name, if n > 0 { " BOM에 넣은 이 모델의 물량도 함께 빠집니다." } else { "" })
        };
        if !self.confirm(&ask) {
            return;
        }
        self.proj.nwlinks.remove(i);
        self.proj.cad_qty.retain(|q| q.from != l.name || !q.key.starts_with(nwqty::NWD));
        self.nwv.sel.clear();
        if !self.proj.nwlinks.iter().any(|o| o.path == l.path) {
            self.nw.forget(&l.path);
        }
        let open = self.nwui.open;
        self.nwui = NwUi { open, tab: self.nwui.tab, ..Default::default() };
        self.dirty = true;
        self.changed();
        self.status = format!("{} {}", t("NWD 링크를 제거했습니다:", "Removed the NWD link:"), l.name);
    }

    /// Turn elements of a linked model into elements of the project.
    pub fn nwd_build(&mut self, which: usize) {
        let Some(s) = self.nw.scene(which).cloned() else { return };
        let only: Option<HashSet<u32>> = self.nwui.only_sel.then(|| self.nwv.sel.iter().filter(|p| p.0 == which).map(|p| p.1).collect());
        let off = self.nwui.off.clone();
        let before = crate::model::UndoEntry::Elements(self.proj.elements.clone(), self.proj.next_id);
        let items = &s.file.info.items;
        let b = crate::nwbuild::build(&mut self.proj, &s, &|i| !off.contains(&items[i].kind) && only.as_ref().map_or(true, |o| o.contains(&(i as u32))), &self.defaults);
        // nothing changed: the undo and redo lists stay as they are (undo-9)
        if b.made.iter().any(|a| a.1 > 0) {
            self.push_entry(before);
        }
        self.changed();
        let vi = self.cur_view;
        self.proj.views[vi].hidden.retain(|c| !b.cats.contains(c));
        self.nwui.msg = crate::nwbuild::summary(&b);
        self.status = self.nwui.msg.clone();
    }

    /// Show an element of a linked model in the tree.
    pub fn nwd_reveal(&mut self, p: Pick) {
        let Some(node) = self.nw_item(p).map(|(s, i)| s.file.info.items[i].node) else { return };
        if self.nwui.which != p.0 {
            self.nwui = NwUi { which: p.0, ..Default::default() };
        }
        self.open_nwd(TREE);
        self.nwui.search.clear();
        self.nwui.reveal = Some(node);
    }

    /// Select everything of the same family, type and size as the picked elements.
    pub fn nwd_select_same(&mut self) {
        let mut add = vec![];
        for (i, _) in self.proj.nwlinks.iter().enumerate() {
            let Some(s) = self.nw.scene(i) else { continue };
            let it = &s.file.info.items;
            let of = |k: usize| (it[k].kind, it[k].category, it[k].family, it[k].typ, it[k].size);
            let keys: HashSet<_> = self.nwv.sel.iter().filter(|p| p.0 == i).filter_map(|p| ((p.1 as usize) < it.len()).then(|| of(p.1 as usize))).collect();
            if !keys.is_empty() {
                add.extend((0..it.len()).filter(|k| keys.contains(&of(*k)) && s.shows(*k)).map(|k| (i, k as u32)));
            }
        }
        self.nwv.sel.extend(add);
        self.status = format!("{} {}", thousands(self.nwv.sel.len()), t("개 NWD 부재가 선택되었습니다.", "NWD elements selected."));
    }

    /// Lines of the context menus for picked elements of linked models.
    pub fn nwd_menu(&mut self, ui: &mut egui::Ui) {
        if self.nwv.sel.is_empty() {
            if self.nw.hides_for_now() && ui.button(t("숨긴 NWD 부재 다시 보기", "Show hidden NWD elements")).clicked() {
                self.nw.show_again();
                ui.close_menu();
            }
            return;
        }
        let first = self.nwv.sel.iter().next().copied();
        ui.label(RichText::new(format!("NWD · {} {}", thousands(self.nwv.sel.len()), t("개 선택", "selected"))).color(theme::TEXT_DIM));
        let mut done = true;
        if ui.button(t("모델 트리에서 보기", "Show in the model tree")).clicked() {
            if let Some(p) = first {
                self.nwd_reveal(p);
            }
        } else if ui.button(t("같은 유형 모두 선택", "Select all of the same type")).clicked() {
            self.nwd_select_same();
        } else if ui.button(t("선택만 보기", "Show only these")).clicked() {
            self.nw_hide_sel(true);
        } else if ui.button(t("숨기기", "Hide")).clicked() {
            self.nw_hide_sel(false);
        } else if ui.button(t("편집할 수 있는 요소로 만들기...", "Turn into editable elements...")).clicked() {
            if let Some(p) = first {
                self.nwui.which = p.0;
            }
            self.open_nwd(BUILD);
            self.nwui.only_sel = true;
        } else {
            done = false;
        }
        if done {
            ui.close_menu();
        }
        ui.separator();
    }

    /// The properties palette for picked elements of linked models.
    pub fn nwd_properties(&mut self, ui: &mut egui::Ui, body: Rect) {
        let picks: Vec<Pick> = self.nwv.sel.iter().copied().collect();
        let Some((s, i)) = picks.first().and_then(|p| self.nw_item(*p)).map(|(s, i)| (s.clone(), i)) else { return };
        let f = &s.file;
        let it = f.info.items[i];
        let many = picks.len() > 1;
        // what it is, as in the type selector of the program's own elements
        let (tr, _) = ui.allocate_exact_size(vec2(body.width(), 56.0), Sense::hover());
        let p = ui.painter().with_clip_rect(tr.intersect(ui.clip_rect()));
        p.rect_filled(tr, 0.0, Color32::WHITE);
        p.line_segment([tr.left_bottom(), tr.right_bottom()], Stroke::new(1.0, theme::GRID_LINE));
        icons::draw(&p, Rect::from_min_size(tr.min + vec2(8.0, 8.0), vec2(40.0, 40.0)), if many { Icon::Filter } else { kind_icon(it.kind) }, true);
        let (l1, l2) = if many {
            (t("NWD 부재 여러 개", "Several NWD elements").to_string(), format!("{} {}", thousands(picks.len()), t("개 선택", "selected")))
        } else if matches!(it.src, Src::Plant | Src::Ifc) {
            // "GIRDER" over "H194*150*6*9", "CS SEAMLESS PIPE" over "Ø100"
            let [cat, typ, size, mark] = [it.category, it.typ, it.size, it.mark].map(|k| f.text(k).to_string());
            let l1 = if typ.is_empty() { it.kind.name().to_string() } else { typ };
            let l2 = [size, mark, cat].into_iter().find(|s| !s.is_empty() && *s != l1).unwrap_or_default();
            (l1, l2)
        } else {
            let fam = [it.family, it.category, it.typ].map(|k| f.text(k)).into_iter().find(|s| !s.is_empty()).unwrap_or("").to_string();
            let typ = [it.typ, it.size].map(|k| f.text(k)).into_iter().find(|s| !s.is_empty() && *s != fam).unwrap_or("").to_string();
            (if fam.is_empty() { it.kind.name().to_string() } else { fam }, typ)
        };
        p.text(tr.min + vec2(58.0, 18.0), Align2::LEFT_CENTER, l1, theme::font(12.5), theme::TEXT);
        p.text(tr.min + vec2(58.0, 37.0), Align2::LEFT_CENTER, l2, theme::font(12.5), Color32::from_rgb(0x44, 0x48, 0x50));
        ui.add_space(3.0);
        ui.horizontal(|ui| {
            ui.add_space(4.0);
            let w = (body.width() - 96.0).max(80.0);
            let (r, _) = ui.allocate_exact_size(vec2(w, 20.0), Sense::hover());
            ui.painter().rect(r, 2.0, Color32::WHITE, Stroke::new(1.0, Color32::from_rgb(0xBC, 0xC3, 0xCC)), egui::StrokeKind::Inside);
            clipped(ui.painter(), r.shrink2(vec2(6.0, 0.0)), &format!("{} ({})", it.kind.name(), thousands(picks.len())), theme::font(12.0), theme::TEXT);
            let r = ui.add(egui::Button::new(t("트리에서", "In tree")).small()).on_hover_text(t("NWD 모델 창의 트리에서 보기", "Show it in the tree of the NWD model window"));
            self.marks.insert("nwd_prop_tree", r.rect);
            if r.clicked() {
                self.nwd_reveal(picks[0]);
            }
        });
        ui.add_space(3.0);

        let level = nwqty::level_of(&self.proj.levels, &s, i);
        let level = self.proj.level_name(level);
        let height = (ui.available_height() - 4.0).max(40.0);
        let shut = &mut self.nwui.shut;
        let line = |ui: &mut egui::Ui, k: &str, v: &str| {
            let vr = row(ui, k, 22.0);
            value_text(ui, vr, v, false);
            if v.chars().count() > 14 || k.chars().count() > 14 {
                let whole = Rect::from_min_max(pos2(body.left(), vr.top()), vr.max);
                ui.interact(whole, ui.id().with((k, vr.top() as i32)), Sense::hover()).on_hover_text(format!("{k}\n{v}"));
            }
        };
        let mut group = |ui: &mut egui::Ui, key: &str, label: &str| -> bool {
            let mut open = !shut.contains(key);
            group_header(ui, label, &mut open);
            if open { shut.remove(key) } else { shut.insert(key.to_string()) };
            open
        };
        egui::ScrollArea::vertical().id_salt("nwd_props").max_height(height).auto_shrink([false, false]).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            // measured values stand in for those the file does not have
            let mut kinds: Vec<(Kind, usize)> = vec![];
            let mut sum = (0.0, 0.0, 0.0, 0.0);
            let mut near = false;
            for p in picks.iter().take(20_000) {
                let Some(s) = self.nw.scene(p.0) else { continue };
                let f = &s.file;
                let Some(it) = f.info.items.get(p.1 as usize) else { continue };
                match kinds.iter_mut().find(|k| k.0 == it.kind) {
                    Some(k) => k.1 += 1,
                    None => kinds.push((it.kind, 1)),
                }
                let m = f.measure_of(p.1 as usize);
                let (u, k) = (s.link.unit_mm, s.link.unit_mm / f.m.unit_mm.unwrap_or(1.0));
                let mut or = |a: f64, b: f64| {
                    near |= a <= 0.0 && b > 0.0;
                    if a > 0.0 { a } else { b }
                };
                sum.0 += or(it.len * k, m.len * u) / 1e3;
                sum.1 += or(it.area * k * k, m.area * u * u) / 1e6;
                let vol = or(it.vol * k * k * k, m.vol * u * u * u) / 1e9;
                sum.2 += vol;
                // steel: what the file says it weighs, or its volume of steel
                sum.3 += if it.kg > 0.0 { it.kg } else if matches!(it.kind, Kind::Beam | Kind::Column | Kind::Plate | Kind::Rebar) { vol * 7850.0 } else { 0.0 };
            }
            if group(ui, "sum", t("요약", "Summary")) {
                if many {
                    kinds.sort_by_key(|k| std::cmp::Reverse(k.1));
                    for (k, n) in &kinds {
                        line(ui, k.name(), &format!("{} {}", thousands(*n), t("개", "pieces")));
                    }
                } else {
                    line(ui, t("종류", "Kind"), it.kind.name());
                    line(ui, t("레벨", "Level"), &level);
                    let own = matches!(it.src, Src::Plant | Src::Ifc);
                    let (cat, fam) = if own { (it.category, it.family) } else { (0, 0) };
                    for (k, v) in [(t("유형", "Type"), cat), (t("배관 사양", "Pipe spec"), fam), (t("시스템", "System"), it.system), (t("규격", "Size"), it.size), (t("마크", "Mark"), it.mark), (t("풍량·유량", "Flow"), it.flow)] {
                        if v != 0 && !f.text(v).is_empty() {
                            line(ui, k, f.text(v));
                        }
                    }
                }
                for (k, v, u) in [(t("길이", "Length"), sum.0, Unit::M), (t("면적", "Area"), sum.1, Unit::M2), (t("체적", "Volume"), sum.2, Unit::M3), (t("중량", "Weight"), sum.3, Unit::Kg)] {
                    if v > 0.0 {
                        line(ui, k, &format!("{} {}{}", quantity_text(v, u), u.name(), if near { t(" (형상에서 잼)", " (measured)") } else { "" }));
                    }
                }
                // the same thing once more at the same place
                let twins = f.twins();
                if !many && (twins[i] != NONE || twins.contains(&(i as u32))) {
                    line(ui, t("겹친 부재", "Overlap"), t("같은 자리에 한 번 더 있음 (물량은 한 번만)", "in the model twice here (counted once)"));
                }
                line(ui, t("파일", "File"), &s.link.name);
            }
            if !many {
                let b = &f.m.book;
                for (n, tab) in f.m.node_tabs(it.node).iter().enumerate() {
                    let Some(x) = b.tabs.get(*tab as usize) else { continue };
                    let name = [b.s(x.name), b.s(x.internal)].into_iter().find(|s| !s.is_empty()).unwrap_or("?").to_string();
                    // tabs like "Element" stay as they were left for the next element too
                    if !group(ui, &format!("{}{n}", b.s(x.internal)), &name) {
                        continue;
                    }
                    for p in b.tab_props(*tab) {
                        let k = [b.shown(p.key), b.internal(p.key)].into_iter().find(|s| !s.is_empty()).unwrap_or("?");
                        line(ui, k, &show_value(f, p.v, s.link.unit_mm));
                    }
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_are_written_plainly() {
        assert_eq!(mm_text(3600.0), "3,600 mm");
        assert_eq!(mm_text(1234.56), "1,234.6 mm");
        assert_eq!(mm_text(-0.01), "0 mm");
        assert_eq!(mm_text(-1500.0), "-1,500 mm");
        assert_eq!(plain(2.5, 3), "2.5");
        assert_eq!(plain(100.0, 3), "100");
        assert_eq!(plain(0.12345, 4), "0.1235");
        assert_eq!(day_text(0), "1970-01-01 00:00");
        assert_eq!(day_text(951_782_400), "2000-02-29 00:00");
        assert_eq!(day_text(1_735_689_599), "2024-12-31 23:59");
        assert_eq!(quantity_text(1234.5, Unit::M2), "1,234.50");
        assert_eq!(quantity_text(12.0, Unit::Ea), "12");
    }
}
