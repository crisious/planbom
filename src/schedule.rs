//! Schedules / quantity take-off (BOM) built from the model, with unit prices
//! and amounts.

use crate::app::App;
use crate::i18n::{is_english, t};
use crate::model::*;
use crate::theme;
use eframe::egui::{self, Color32, RichText};
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;


#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Sched {
    Bom,
    Ducts,
    Fittings,
    Pipes,
    Terminals,
    Equipment,
    Electrical,
    Walls,
    Openings,
    Rooms,
}

impl Sched {
    pub const ALL: [Sched; 10] = [
        Sched::Bom,
        Sched::Ducts,
        Sched::Fittings,
        Sched::Pipes,
        Sched::Terminals,
        Sched::Equipment,
        Sched::Electrical,
        Sched::Walls,
        Sched::Openings,
        Sched::Rooms,
    ];
    pub fn title(self) -> &'static str {
        match self {
            Sched::Bom => t("전체 물량표 (BOM)", "Bill of Materials"),
            Sched::Ducts => t("덕트 집계표", "Duct Schedule"),
            Sched::Fittings => t("피팅 집계표", "Fitting Schedule"),
            Sched::Pipes => t("배관 집계표", "Pipe Schedule"),
            Sched::Terminals => t("공기 터미널 집계표", "Air Terminal Schedule"),
            Sched::Equipment => t("기계 장비 집계표", "Mechanical Equipment Schedule"),
            Sched::Electrical => t("전기 집계표", "Electrical Schedule"),
            Sched::Walls => t("벽 집계표", "Wall Schedule"),
            Sched::Openings => t("문/창 집계표", "Door & Window Schedule"),
            Sched::Rooms => t("룸 집계표", "Room Schedule"),
        }
    }
    /// Header of the unit price column.
    fn price_header(self) -> &'static str {
        match self {
            Sched::Ducts | Sched::Walls => t("단가 (원/m²)", "Unit price (KRW/m²)"),
            Sched::Pipes => t("단가 (원/m)", "Unit price (KRW/m)"),
            Sched::Fittings | Sched::Terminals | Sched::Equipment | Sched::Openings => t("단가 (원/EA)", "Unit price (KRW/EA)"),
            _ => t("단가 (원)", "Unit price (KRW)"),
        }
    }
}

pub struct Row {
    pub cells: Vec<String>,
    pub ids: Vec<u64>,
    /// price key and quantity the unit price applies to
    pub price: Option<(String, f64)>,
}

fn row(cells: Vec<String>, ids: Vec<u64>, key: String, qty: f64) -> Row {
    Row { cells, ids, price: Some((key, qty)) }
}

pub struct Table {
    pub headers: Vec<&'static str>,
    pub rows: Vec<Row>,
    pub totals: Option<Vec<String>>,
    /// column holding the (editable) unit price
    pub price_col: Option<usize>,
    /// priced rows without a unit price yet
    pub missing: usize,
    /// sum of all amounts (KRW)
    pub amount: f64,
}

impl Table {
    fn new(headers: Vec<&'static str>, rows: Vec<Row>, totals: Option<Vec<String>>) -> Table {
        Table { headers, rows, totals, price_col: None, missing: 0, amount: 0.0 }
    }

    pub fn to_csv(&self) -> String {
        let esc = |s: &str| {
            if s.contains(',') || s.contains('"') || s.contains('\n') {
                format!("\"{}\"", s.replace('"', "\"\""))
            } else {
                s.to_string()
            }
        };
        let mut out = String::from("\u{FEFF}");
        out += &self.headers.iter().map(|h| esc(h)).collect::<Vec<_>>().join(",");
        out.push('\n');
        for r in &self.rows {
            out += &r.cells.iter().map(|c| esc(c)).collect::<Vec<_>>().join(",");
            out.push('\n');
        }
        if let Some(tt) = &self.totals {
            out += &tt.iter().map(|c| esc(c)).collect::<Vec<_>>().join(",");
            out.push('\n');
        }
        out
    }
}

fn m(v: f32) -> String {
    format!("{:.2}", v)
}

/// Whole won with thousands separators: 1234567 -> "1,234,567".
pub fn won(v: f64) -> String {
    let n = v.round() as i64;
    let s = n.unsigned_abs().to_string();
    let mut out = String::new();
    for (i, ch) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    if n < 0 {
        format!("-{out}")
    } else {
        out
    }
}



/// The doors and windows of each wall (their areas, mm², in the order of the elements),
/// found in one pass over the model.
pub fn openings(proj: &Project) -> HashMap<u64, Vec<f32>> {
    let mut out: HashMap<u64, Vec<f32>> = HashMap::new();
    for o in &proj.elements {
        match &o.kind {
            Kind::Door { host, w, h, .. } | Kind::Window { host, w, h, .. } => out.entry(*host).or_default().push(w * h),
            _ => {}
        }
    }
    out
}

/// A wall's area (m²) less its doors and windows.
fn wall_area(e: &Element, holes: &HashMap<u64, Vec<f32>>) -> f32 {
    if let Kind::Wall { a, b, h, .. } = &e.kind {
        let mut area = a.dist(*b) * h;
        for x in holes.get(&e.id).into_iter().flatten() {
            area -= x;
        }
        area.max(0.0) / 1.0e6
    } else {
        0.0
    }
}

/// 5B V8: what an element adds to the take-off: its price key and quantity (m² of wall and
/// duct, m of pipe and tray, otherwise 1 EA). The BOM and the cost heatmap both use it.
pub fn element_quantity(proj: &Project, e: &Element) -> Option<(String, f64)> {
    let holes = if matches!(e.kind, Kind::Wall { .. }) { openings(proj) } else { HashMap::new() };
    quantity_with(e, &holes)
}

/// [`element_quantity`] with the openings of [`openings`] found once.
pub fn quantity_with(e: &Element, holes: &HashMap<u64, Vec<f32>>) -> Option<(String, f64)> {
    let key = price_key(e)?;
    let q: f32 = match &e.kind {
        Kind::Wall { .. } => wall_area(e, holes),
        Kind::Duct { a, b, w, h, .. } => duct_area(*a, *b, *w, *h),
        Kind::Pipe { a, b, .. } | Kind::Tray { a, b, .. } => a.dist(*b) / 1000.0,
        _ => 1.0,
    };
    Some((key, q as f64))
}

/// A whole mm as the price keys write it (`{:.0}`: halves to even).
pub fn whole(v: f32) -> i64 {
    v.round_ties_even() as i64
}

/// `400x300`: the size in the tables and in the price keys alike.
pub fn size_text(w: f32, h: f32) -> String {
    format!("{:.0}x{:.0}", w, h)
}

/// Surface area (m²) of a rectangular duct run.
fn duct_area(a: P2, b: P2, w: f32, h: f32) -> f32 {
    2.0 * (w + h) / 1000.0 * a.dist(b) / 1000.0
}

// ---------------------------------------------------------------------------
// price keys (language independent, stored in the project file)
// ---------------------------------------------------------------------------

fn sys_key(s: DuctSys) -> &'static str {
    match s {
        DuctSys::Supply => "supply",
        DuctSys::Return => "return",
        DuctSys::Exhaust => "exhaust",
    }
}

fn fit_key(f: &Fitting) -> String {
    let cat = match f.cat {
        Cat::Duct => "duct",
        Cat::Pipe => "pipe",
        Cat::Tray => "tray",
        _ => "other",
    };
    let kind = match f.kind {
        FitKind::Elbow => "elbow",
        FitKind::Tee => "tee",
        FitKind::Cross => "cross",
        FitKind::Transition => "transition",
    };
    format!("fit:{cat}:{kind}:{}", f.size)
}

/// Price key of an element, if it is priced.
pub fn price_key(e: &Element) -> Option<String> {
    Some(match &e.kind {
        Kind::Duct { w, h, .. } => format!("duct:{}", size_text(*w, *h)),
        Kind::Pipe { dia, .. } => format!("pipe:{:.0}", dia),
        Kind::Terminal { size, sys, .. } => format!("term:{}:{:.0}", sys_key(*sys), size),
        Kind::Equip { et: EquipType::Custom(id), .. } => format!("part:{id}"),
        Kind::Equip { et, .. } => format!("equip:{:?}", et).to_lowercase(),
        Kind::Sprinkler { .. } => "sprinkler".into(),
        Kind::Tray { w, h, .. } => format!("tray:{}", size_text(*w, *h)),
        Kind::Light { w, d, .. } => format!("light:{}", size_text(*w, *d)),
        Kind::Panel { .. } => "panel".into(),
        Kind::Wall { wt, .. } => format!("wall:{:?}", wt).to_lowercase(),
        Kind::Door { w, h, .. } => format!("door:{}", size_text(*w, *h)),
        Kind::Window { w, h, .. } => format!("window:{}", size_text(*w, *h)),
        Kind::Column { w, d, .. } => format!("column:{}", size_text(*w, *d)),
        _ => return None,
    })
}

/// Numbers in a size text: "400x300" -> [400, 300], "Ø80" -> [80].
fn nums(s: &str) -> Vec<f64> {
    s.split(|c: char| !c.is_ascii_digit() && c != '.').filter_map(|x| x.parse::<f64>().ok()).collect()
}

fn round_to(v: f64, step: f64) -> f64 {
    (v / step).round() * step
}

/// Illustrative unit price (KRW) for a key — a starting point to be replaced
/// with real quotation prices.
pub fn example_price(key: &str) -> Option<f64> {
    let mut parts = key.splitn(2, ':');
    let kind = parts.next()?;
    let rest = parts.next().unwrap_or("");
    let n = nums(rest);
    let first = n.first().copied().unwrap_or(0.0);
    let second = n.get(1).copied().unwrap_or(first);
    Some(match kind {
        // galvanised rectangular duct, supplied and installed, per m² of surface
        "duct" => match first.max(second) {
            l if l <= 450.0 => 52_000.0,
            l if l <= 750.0 => 56_000.0,
            l if l <= 1500.0 => 63_000.0,
            l if l <= 2250.0 => 72_000.0,
            _ => 80_000.0,
        },
        // steel pipe, per m
        "pipe" => {
            let table = [
                (15.0, 14_000.0),
                (20.0, 16_000.0),
                (25.0, 19_000.0),
                (32.0, 23_000.0),
                (40.0, 26_000.0),
                (50.0, 32_000.0),
                (65.0, 41_000.0),
                (80.0, 48_000.0),
                (100.0, 62_000.0),
                (125.0, 80_000.0),
                (150.0, 98_000.0),
                (200.0, 140_000.0),
                (250.0, 185_000.0),
                (300.0, 235_000.0),
            ];
            let mut v = table[table.len() - 1].1;
            for w in table.windows(2) {
                if first <= w[0].0 {
                    v = w[0].1;
                    break;
                }
                if first <= w[1].0 {
                    let k = (first - w[0].0) / (w[1].0 - w[0].0);
                    v = w[0].1 + (w[1].1 - w[0].1) * k;
                    break;
                }
            }
            round_to(v, 100.0)
        }
        "fit" => {
            let mut p = rest.splitn(3, ':');
            let cat = p.next().unwrap_or("");
            let fk = p.next().unwrap_or("");
            let sz = nums(p.next().unwrap_or(""));
            let a = sz.first().copied().unwrap_or(100.0);
            let b = sz.get(1).copied().unwrap_or(a);
            let v = match (cat, fk) {
                ("duct", "elbow") => 30_000.0 + 60.0 * (a + b),
                ("duct", "tee") => 40_000.0 + 80.0 * (a + b),
                ("duct", "cross") => 50_000.0 + 100.0 * (a + b),
                ("duct", _) => 25_000.0 + 50.0 * (a + b),
                ("pipe", "elbow") => 3_000.0 + 120.0 * a,
                ("pipe", "tee") => 4_000.0 + 180.0 * a,
                ("pipe", "cross") => 5_000.0 + 220.0 * a,
                ("pipe", _) => 3_000.0 + 100.0 * a,
                ("tray", _) => 25_000.0 + 60.0 * a,
                _ => 20_000.0,
            };
            round_to(v, 100.0)
        }
        "term" => {
            let s = n.first().copied().unwrap_or(450.0);
            if rest.starts_with("supply") {
                round_to(40_000.0 + 90.0 * s, 100.0)
            } else {
                round_to(30_000.0 + 60.0 * s, 100.0)
            }
        }
        "equip" => match rest {
            "ahu" => 28_000_000.0,
            "fcu" => 1_350_000.0,
            "fan" => 1_800_000.0,
            "pump" => 2_600_000.0,
            "chiller" => 65_000_000.0,
            _ => 1_000_000.0,
        },
        "sprinkler" => 18_000.0,
        "tray" => round_to(15_000.0 + 70.0 * first, 100.0),
        "light" => 95_000.0,
        "panel" => 1_800_000.0,
        "wall" => match rest {
            "ext300" => 190_000.0,
            "int200" => 125_000.0,
            "part100" => 48_000.0,
            "parapet" => 160_000.0,
            _ => 100_000.0,
        },
        "door" => 380_000.0,
        "window" => round_to(250_000.0 * (first * second / 1.0e6).max(0.5), 1000.0),
        "column" => 650_000.0,
        _ => return None,
    })
}

/// Example prices for every priced item in the project.
pub fn example_prices_for(proj: &Project) -> BTreeMap<String, f64> {
    let joins = compute_joins(proj);
    let mut out = BTreeMap::new();
    for s in [Sched::Bom] {
        for r in build(s, proj, &joins, None).rows {
            if let Some((k, _)) = r.price {
                if let Some(v) = crate::parts::example_price(proj, &k).or_else(|| example_price(&k)) {
                    out.insert(k, v);
                }
            }
        }
    }
    out
}

/// Append unit price and amount columns.
fn add_prices(tb: &mut Table, proj: &Project, header: &'static str) {
    if !tb.rows.iter().any(|r| r.price.is_some()) {
        return;
    }
    tb.price_col = Some(tb.headers.len());
    tb.headers.push(header);
    tb.headers.push(t("금액 (원)", "Amount (KRW)"));
    let mut total = 0.0;
    let mut missing = 0;
    for r in &mut tb.rows {
        match &r.price {
            Some((k, q)) => match proj.prices.get(k) {
                Some(&up) if up > 0.0 => {
                    let amount = (up * q).round();
                    total += amount;
                    r.cells.push(if proj.example_prices.contains(k){format!("{} ({})",won(up),t("예시","Example"))}else{won(up)});
                    r.cells.push(won(amount));
                }
                _ => {
                    missing += 1;
                    r.cells.push("-".into());
                    r.cells.push("-".into());
                }
            },
            None => {
                r.cells.push(String::new());
                r.cells.push(String::new());
            }
        }
    }
    let n = tb.headers.len();
    let mut tt = tb.totals.take().unwrap_or_else(|| {
        let mut v = vec![String::new(); n - 2];
        v[0] = t("합계", "Total").into();
        v
    });
    tt.push(String::new());
    tt.push(won(total));
    tb.totals = Some(tt);
    tb.missing = missing;
    tb.amount = total;
}

pub fn build(s: Sched, proj: &Project, joins: &Joins, level: Option<usize>) -> Table {
    let mut tb = build_table(s, proj, joins, level);
    if s != Sched::Rooms {
        add_prices(&mut tb, proj, s.price_header());
    }
    tb
}

fn build_table(s: Sched, proj: &Project, joins: &Joins, level: Option<usize>) -> Table {
    let els: Vec<&Element> = proj.elements.iter().filter(|e| level.map_or(true, |l| e.level == l)).collect();
    // Allocate a rise once, to its lower landing, even when schedules
    // are exported one storey at a time. No new model element or price.
    use crate::mepnet::RunClass;
    let section = |name: &str, riser: bool| if riser { format!("{} ({})", name, t("층간 입상", "Riser")) } else { name.to_string() };
    let rises = || crate::mepnet::riser_links(proj).into_iter()
        .filter(|l| level.is_none_or(|i| i == l.lower_level));
    let mut rows: Vec<Row> = vec![];
    let ea = t("EA", "EA");
    match s {
        Sched::Ducts => {
            let mut g: BTreeMap<(DuctSys, bool, i64, i64), (usize, f32, Vec<u64>)> = BTreeMap::new();
            for e in &els {
                if let Kind::Duct { a, b, w, h, sys, .. } = &e.kind {
                    let ent = g.entry((*sys, false, -whole(*w), -whole(*h))).or_default();
                    ent.0 += 1;
                    ent.1 += a.dist(*b);
                    ent.2.push(e.id);
                }
            }
            for l in rises() {
                if let RunClass::Duct(sys) = l.class {
                    let entry = g.entry((sys, true, -whole(l.w), -whole(l.h))).or_default();
                    entry.0 += 1;
                    entry.1 += l.len_mm;
                    entry.2.push(l.lower);
                }
            }
            let (mut tc, mut tl, mut ta, mut tw) = (0usize, 0.0f32, 0.0f32, 0.0f32);
            for ((sys, riser, w, h), (n, len, ids)) in g {
                let (w, h) = (-w as f32, -h as f32);
                let lm = len / 1000.0;
                let area = 2.0 * (w + h) / 1000.0 * lm;
                let kg = area * crate::autoroute::gauge_for_side(w.max(h)) * 7.85;
                tc += n;
                tl += lm;
                ta += area;
                tw += kg;
                rows.push(row(
                    vec![section(sys.name(), riser), size_text(w, h), n.to_string(), m(lm), m(area), format!("{:.1}", kg)],
                    ids,
                    format!("duct:{}", size_text(w, h)),
                    area as f64,
                ));
            }
            Table::new(
                vec![t("시스템 유형", "System Type"), t("크기", "Size"), t("개수", "Count"), t("길이 (m)", "Length (m)"), t("표면적 (m²)", "Surface (m²)"), t("중량 (kg)", "Weight (kg)")],
                rows,
                Some(vec![t("합계", "Total").into(), String::new(), tc.to_string(), m(tl), m(ta), format!("{:.1}", tw)]),
            )
        }
        Sched::Fittings => {
            let mut g: BTreeMap<(String, String, FitKind, String), (usize, Vec<u64>, String)> = BTreeMap::new();
            for f in joins.fittings.iter().filter(|f| level.map_or(true, |l| f.level == l)) {
                let ent = g.entry((f.cat.name().to_string(), f.sys.clone(), f.kind, f.size.clone())).or_insert_with(|| (0, vec![], fit_key(f)));
                ent.0 += 1;
                ent.1.extend(f.ids.iter().copied());
            }
            let mut total = 0;
            for ((cat, sys, kind, size), (n, ids, key)) in g {
                total += n;
                rows.push(row(vec![cat, sys, kind.name().into(), size, n.to_string()], ids, key, n as f64));
            }
            Table::new(
                vec![t("범주", "Category"), t("시스템", "System"), t("피팅", "Fitting"), t("크기", "Size"), t("개수", "Count")],
                rows,
                Some(vec![t("합계", "Total").into(), String::new(), String::new(), String::new(), total.to_string()]),
            )
        }
        Sched::Pipes => {
            let mut g: BTreeMap<(PipeSys, bool, i64), (usize, f32, Vec<u64>)> = BTreeMap::new();
            for e in &els {
                if let Kind::Pipe { a, b, dia, sys, .. } = &e.kind {
                    let ent = g.entry((*sys, false, -whole(*dia))).or_default();
                    ent.0 += 1;
                    ent.1 += a.dist(*b);
                    ent.2.push(e.id);
                }
            }
            for l in rises() {
                if let RunClass::Pipe(sys) = l.class {
                    let entry = g.entry((sys, true, -whole(l.w))).or_default();
                    entry.0 += 1;
                    entry.1 += l.len_mm;
                    entry.2.push(l.lower);
                }
            }
            let (mut tc, mut tl, mut tw) = (0usize, 0.0f32, 0.0f32);
            let mut incomplete = false;
            for ((sys, riser, dia), (n, len, ids)) in g {
                let dia = -dia as f32;
                let lm = len / 1000.0;
                let kg = crate::mepdim::for_system(sys,dia).map(|d|lm*d.kg_m);
                incomplete |= kg.is_none();
                tc += n;
                tl += lm;
                tw += kg.unwrap_or_default();
                rows.push(row(vec![section(sys.name(), riser), format!("Ø{:.0}", dia), n.to_string(), m(lm), kg.map_or_else(|| "규격표에 없음".to_owned(),|v|format!("{v:.1}"))], ids, format!("pipe:{:.0}", dia), lm as f64));
            }
            Table::new(
                vec![t("시스템 유형", "System Type"), t("지름", "Diameter"), t("개수", "Count"), t("길이 (m)", "Length (m)"), t("중량 (kg)", "Weight (kg)")],
                rows,
                Some(vec![t("합계", "Total").into(), String::new(), tc.to_string(), m(tl), if incomplete {format!("{tw:.1} (일부 제외)")} else {format!("{tw:.1}")}]),
            )
        }
        Sched::Terminals => {
            let mut g: BTreeMap<(DuctSys, i64, i64), (usize, Vec<u64>)> = BTreeMap::new();
            for e in &els {
                if let Kind::Terminal { size, flow, sys, .. } = &e.kind {
                    let ent = g.entry((*sys, whole(*size), *flow as i64)).or_default();
                    ent.0 += 1;
                    ent.1.push(e.id);
                }
            }
            let (mut tc, mut tf) = (0usize, 0.0f32);
            for ((sys, size, flow), (n, ids)) in g {
                tc += n;
                tf += flow as f32 * n as f32;
                let kind = if sys == DuctSys::Supply { t("4방향 디퓨저", "4-Way Diffuser") } else { t("그릴", "Grille") };
                rows.push(row(
                    vec![kind.into(), sys.name().into(), format!("{}x{}", size, size), flow.to_string(), n.to_string(), (flow * n as i64).to_string()],
                    ids,
                    format!("term:{}:{}", sys_key(sys), size),
                    n as f64,
                ));
            }
            Table::new(
                vec![t("유형", "Type"), t("시스템", "System"), t("크기", "Size"), t("풍량 (m³/h)", "Airflow (m³/h)"), t("개수", "Count"), t("총 풍량 (m³/h)", "Total airflow (m³/h)")],
                rows,
                Some(vec![t("합계", "Total").into(), String::new(), String::new(), String::new(), tc.to_string(), format!("{:.0}", tf)]),
            )
        }
        Sched::Equipment => {
            let mut list: Vec<&&Element> = els.iter().filter(|e| e.cat() == Cat::Equip).collect();
            list.sort_by_key(|e| match &e.kind {
                Kind::Equip { name, .. } => name.clone(),
                _ => String::new(),
            });
            for e in &list {
                if let Kind::Equip { name, et, w, d, h, .. } = &e.kind {
                    rows.push(row(
                        vec![name.clone(), et.label(), proj.level_name(e.level), format!("{:.0} x {:.0} x {:.0}", w, d, h), e.note.clone()],
                        vec![e.id],
                        price_key(e).unwrap_or_default(),
                        1.0,
                    ));
                }
            }
            Table::new(
                vec![t("마크", "Mark"), t("유형", "Type"), t("레벨", "Level"), t("크기 (W x D x H)", "Size (W x D x H)"), t("주석", "Comments")],
                rows,
                Some(vec![t("합계", "Total").into(), format!("{} {}", list.len(), ea), String::new(), String::new(), String::new()]),
            )
        }
        Sched::Electrical => {
            // 4C W2: the system last in the key, so without a communication tray the rows are as before
            let mut trays: BTreeMap<(bool, i64, i64, TraySys), (f32, Vec<u64>)> = BTreeMap::new();
            let mut lights: BTreeMap<(i64, i64), Vec<u64>> = BTreeMap::new();
            let mut panels: Vec<(String, u64)> = vec![];
            for e in &els {
                match &e.kind {
                    Kind::Tray { a, b, w, h, sys, .. } => {
                        let ent = trays.entry((false, whole(*w), whole(*h), *sys)).or_default();
                        ent.0 += a.dist(*b);
                        ent.1.push(e.id);
                    }
                    Kind::Light { w, d, .. } => lights.entry((whole(*w), whole(*d))).or_default().push(e.id),
                    Kind::Panel { name, .. } => panels.push((name.clone(), e.id)),
                    _ => {}
                }
            }
            for l in rises() {
                let RunClass::Tray(sys) = l.class else { continue };
                let entry = trays.entry((true, whole(l.w), whole(l.h), sys)).or_default();
                entry.0 += l.len_mm;
                entry.1.push(l.lower);
            }
            for ((riser, w, h, sys), (len, ids)) in trays {
                let name = if sys.is_power() { Cat::Tray.name().to_string() } else { format!("{} ({})", Cat::Tray.name(), sys.name()) };
                rows.push(row(vec![section(&name, riser), format!("{}x{}", w, h), "m".into(), m(len / 1000.0)], ids, format!("tray:{}x{}", w, h), len as f64 / 1000.0));
            }
            for ((w, d), ids) in lights {
                let n = ids.len();
                rows.push(row(vec![Cat::Light.name().into(), format!("{} {}x{}", t("LED 매입등", "LED Troffer"), w, d), ea.into(), n.to_string()], ids, format!("light:{}x{}", w, d), n as f64));
            }
            for (name, id) in panels {
                rows.push(row(vec![Cat::Panel.name().into(), format!("{} {}", t("분전반", "Panelboard"), name), ea.into(), "1".into()], vec![id], "panel".into(), 1.0));
            }
            Table::new(vec![t("범주", "Category"), t("규격", "Specification"), t("단위", "Unit"), t("수량", "Quantity")], rows, None)
        }
        Sched::Walls => {
            let holes = openings(proj);
            let mut g: BTreeMap<WallType, (usize, f32, f32, f32, Vec<u64>)> = BTreeMap::new();
            for e in &els {
                if let Kind::Wall { a, b, t: th, wt, .. } = &e.kind {
                    let area = wall_area(e, &holes);
                    let ent = g.entry(*wt).or_default();
                    ent.0 += 1;
                    ent.1 += a.dist(*b) / 1000.0;
                    ent.2 += area;
                    ent.3 += area * th / 1000.0;
                    ent.4.push(e.id);
                }
            }
            let (mut tl, mut ta, mut tv) = (0.0, 0.0, 0.0);
            for (wt, (n, l, a, v, ids)) in g {
                tl += l;
                ta += a;
                tv += v;
                rows.push(row(vec![wt.name().into(), n.to_string(), m(l), m(a), m(v)], ids, format!("wall:{:?}", wt).to_lowercase(), a as f64));
            }
            Table::new(
                vec![t("유형", "Type"), t("개수", "Count"), t("길이 (m)", "Length (m)"), t("면적 (m²)", "Area (m²)"), t("체적 (m³)", "Volume (m³)")],
                rows,
                Some(vec![t("합계", "Total").into(), String::new(), m(tl), m(ta), m(tv)]),
            )
        }
        Sched::Openings => {
            let mut g: BTreeMap<(u8, i64, i64), Vec<u64>> = BTreeMap::new();
            for e in &els {
                match &e.kind {
                    Kind::Door { w, h, .. } => g.entry((0, whole(*w), whole(*h))).or_default().push(e.id),
                    Kind::Window { w, h, .. } => g.entry((1, whole(*w), whole(*h))).or_default().push(e.id),
                    _ => {}
                }
            }
            for ((k, w, h), ids) in g {
                let (c, ty, key) = if k == 0 {
                    (Cat::Door.name(), if door_leaves(w as f32) == 2 { t("양여닫이", "Double-Flush") } else { t("외여닫이", "Single-Flush") }, format!("door:{}x{}", w, h))
                } else {
                    (Cat::Window.name(), t("고정창", "Fixed"), format!("window:{}x{}", w, h))
                };
                let n = ids.len();
                rows.push(row(vec![c.into(), ty.into(), w.to_string(), h.to_string(), n.to_string()], ids, key, n as f64));
            }
            Table::new(vec![t("범주", "Category"), t("유형", "Type"), t("폭", "Width"), t("높이", "Height"), t("개수", "Count")], rows, None)
        }
        Sched::Rooms => {
            let mut list: Vec<(String, String, String, f32, f32, u64)> = vec![];
            for e in &els {
                if let Kind::Room { a, b, name, num } = &e.kind {
                    let w = (b.x - a.x).abs();
                    let h = (b.y - a.y).abs();
                    list.push((num.clone(), name.clone(), proj.level_name(e.level), w * h / 1.0e6, 2.0 * (w + h) / 1000.0, e.id));
                }
            }
            list.sort_by(|a, b| a.0.cmp(&b.0));
            let total: f32 = list.iter().map(|r| r.3).sum::<f32>() + 0.0;
            for (num, name, lvl, area, per, id) in list {
                rows.push(Row { cells: vec![num, name, lvl, m(area), m(per)], ids: vec![id], price: None });
            }
            Table::new(
                vec![t("번호", "Number"), t("이름", "Name"), t("레벨", "Level"), t("면적 (m²)", "Area (m²)"), t("둘레 (m)", "Perimeter (m)")],
                rows,
                Some(vec![t("합계", "Total").into(), String::new(), String::new(), m(total), String::new()]),
            )
        }
        Sched::Bom => {
            // (order, category, item, spec) -> (qty, ids); unit and price key alongside
            type K = (u8, String, String, String);
            let mut g: BTreeMap<K, (f32, Vec<u64>)> = BTreeMap::new();
            let mut units: BTreeMap<K, &'static str> = BTreeMap::new();
            let mut keys: BTreeMap<K, String> = BTreeMap::new();
            // 5B V8: the quantity and key of [`quantity_with`], the same as the cost heatmap's
            let holes = openings(proj);
            let mut put = |order: u8, cat: &str, item: String, spec: String, unit: &'static str, e: &Element| {
                let k: K = (order, cat.to_string(), item, spec);
                units.insert(k.clone(), unit);
                let (pk, q) = quantity_with(e, &holes).map_or((None, 0.0), |(k, q)| (Some(k), q as f32));
                if let Some(pk) = pk {
                    keys.insert(k.clone(), pk);
                }
                let ent = g.entry(k).or_insert((0.0, vec![]));
                ent.0 += q;
                ent.1.push(e.id);
            };
            for e in &els {
                let c = e.cat().name();
                match &e.kind {
                    Kind::Wall { wt, .. } => put(1, c, wt.name().into(), t("면적", "Area").into(), "m²", e),
                    Kind::Door { w, h, .. } => put(2, c, if door_leaves(*w) == 2 { t("양여닫이 문", "Double door") } else { t("외여닫이 문", "Single door") }.into(), format!("{:.0} x {:.0}", w, h), "EA", e),
                    Kind::Window { w, h, .. } => put(3, c, t("고정창", "Fixed window").into(), format!("{:.0} x {:.0}", w, h), "EA", e),
                    Kind::Column { w, d, .. } => put(4, c, t("콘크리트 기둥", "Concrete column").into(), format!("{:.0} x {:.0}", w, d), "EA", e),
                    Kind::Duct { w, h, sys, .. } => put(10, c, format!("{} ({})", t("사각 덕트", "Rect. duct"), sys.name()), size_text(*w, *h), "m²", e),
                    Kind::Terminal { size, sys, .. } => {
                        let name = if *sys == DuctSys::Supply { t("디퓨저", "Diffuser") } else { t("그릴", "Grille") };
                        put(12, c, format!("{} ({})", name, sys.name()), size_text(*size, *size), "EA", e)
                    }
                    Kind::Equip { et: EquipType::Custom(id), w, d, h, .. } => put(14, c, crate::parts::part_name(*id).unwrap_or_else(|| t("사용자 부품", "Custom part").into()), crate::parts::spec(*id, *w, *d, *h), "EA", e),
                    Kind::Equip { et, w, d, h, .. } => put(13, c, et.name().into(), format!("{:.0}x{:.0}x{:.0}", w, d, h), "EA", e),
                    Kind::Pipe { dia, sys, .. } => put(20, c, format!("{} ({})", t("강관", "Steel pipe"), sys.name()), format!("Ø{:.0}", dia), "m", e),
                    Kind::Sprinkler { .. } => put(22, c, t("스프링클러 헤드", "Sprinkler head").into(), "K80".into(), "EA", e),
                    Kind::Tray { w, h, sys, .. } => {
                        // 4C W2: a communication tray has its own row; power keeps the old one
                        let item = if sys.is_power() { t("사다리형 트레이", "Ladder tray").to_string() } else { format!("{} ({})", t("사다리형 트레이", "Ladder tray"), sys.name()) };
                        put(30, c, item, size_text(*w, *h), "m", e)
                    }
                    Kind::Light { w, d, .. } => put(31, c, t("LED 매입등", "LED troffer").into(), size_text(*w, *d), "EA", e),
                    Kind::Panel { .. } => put(32, c, t("분전반", "Panelboard").into(), "-".into(), "EA", e),
                    _ => {}
                }
            }
            for l in rises() {
                let (order, cat, spec, unit, qty, price) = match l.class {
                    RunClass::Pipe(_) => (20, Cat::Pipe, format!("Ø{:.0}", l.w), "m", l.len_mm / 1000., format!("pipe:{:.0}", l.w)),
                    RunClass::Duct(_) => (10, Cat::Duct, size_text(l.w, l.h), "m²", 2. * (l.w + l.h) * l.len_mm / 1e6, format!("duct:{}", size_text(l.w, l.h))),
                    RunClass::Tray(_) => (30, Cat::Tray, size_text(l.w, l.h), "m", l.len_mm / 1000., format!("tray:{}", size_text(l.w, l.h))),
                };
                let item = format!("{} ({})", t("층간 입상", "Riser"), l.class.label());
                let k = (order, cat.name().into(), item, spec);
                units.insert(k.clone(), unit);
                keys.insert(k.clone(), price);
                let entry = g.entry(k).or_default();
                entry.0 += qty;
                entry.1.push(l.lower);
            }
            for f in joins.fittings.iter().filter(|f| level.map_or(true, |l| f.level == l)) {
                let order = if f.cat == Cat::Duct { 11 } else if f.cat == Cat::Pipe { 21 } else { 33 };
                let cat = format!("{} {}", f.cat.name(), t("피팅", "fittings"));
                let key = (order, cat.clone(), format!("{} ({})", f.kind.name(), f.sys), f.size.clone());
                units.insert(key.clone(), "EA");
                keys.insert(key.clone(), fit_key(f));
                let ent = g.entry(key).or_insert((0.0, vec![]));
                ent.0 += 1.0;
                ent.1.extend(f.ids.iter().copied());
            }
            let mut no = 0;
            for (key, (q, ids)) in g {
                no += 1;
                let unit = units.get(&key).copied().unwrap_or("EA");
                let qty = if unit == "EA" { format!("{:.0}", q) } else { m(q) };
                let price = keys.get(&key).map(|k| (k.clone(), if unit == "EA" { q.round() as f64 } else { q as f64 }));
                rows.push(Row { cells: vec![no.to_string(), key.1.clone(), key.2.clone(), key.3.clone(), unit.into(), qty], ids, price });
            }
            // counted in linked drawings and models: the same item of several files is one row
            let mut cad: BTreeMap<(String, String, String, String), (f64, String)> = BTreeMap::new();
            for q in proj.cad_qty.iter().filter(|q| level.map_or(true, |l| q.level == l)) {
                if proj.quantity_on_hold(q) { continue; }
                let cat = crate::nwqty::bom_category(q).unwrap_or_else(|| t("도면 물량", "From drawing").to_string());
                let e = cad.entry((cat, q.item.clone(), q.spec.clone(), q.unit.clone())).or_insert((0.0, q.price_key()));
                e.0 += q.qty;
            }
            for ((cat, item, spec, unit), (q, key)) in cad {
                no += 1;
                let qty = if unit == "EA" { format!("{:.0}", q) } else { format!("{:.2}", q) };
                rows.push(Row { cells: vec![no.to_string(), cat, item, if spec.is_empty() { "-".into() } else { spec }, unit, qty], ids: vec![], price: Some((key, q)) });
            }
            Table::new(vec![t("번호", "No."), t("범주", "Category"), t("품목", "Item"), t("규격", "Specification"), t("단위", "Unit"), t("수량", "Quantity")], rows, None)
        }
    }
}

/// The widest the category, item and size columns of the BOM may be (∞ for the others), so
/// that the whole table fits the width of the window: the category and size are held to a
/// sensible width and the item gets what is left, at least enough to tell names apart.
fn fit_columns(ui: &egui::Ui, table: &Table) -> Vec<f32> {
    let font = egui::TextStyle::Body.resolve(ui.style());
    let wide = |s: &str| ui.fonts(|f| f.layout_no_wrap(s.to_owned(), font.clone(), Color32::BLACK).size().x);
    // each column as wide as its longest text (in letters: measuring them all would be slow)
    let need: Vec<f32> = (0..table.headers.len())
        .map(|c| {
            let long = table.rows.iter().filter_map(|r| r.cells.get(c)).max_by_key(|s| s.chars().count()).map_or(0.0, |s| wide(s));
            // a unit price is typed in a box a little wider than its text
            let pad = if Some(c) == table.price_col { 12.0 } else { 0.0 };
            (long + pad).max(wide(table.headers[c])).max(56.0)
        })
        .collect();
    let mut caps = vec![f32::INFINITY; need.len()];
    if need.len() < 4 {
        return caps;
    }
    caps[1] = need[1].min(190.0);
    caps[3] = need[3].min(160.0);
    let others: f32 = need.iter().enumerate().filter(|(c, _)| ![1, 2, 3].contains(c)).map(|(_, w)| *w).sum();
    let gaps = 14.0 * (need.len() - 1) as f32 + 18.0;
    caps[2] = (ui.available_width() - others - gaps - caps[1] - caps[3]).max(180.0).min(need[2]);
    caps
}

impl App {
    /// The table of a schedule, made again only when something it lists has changed (the long
    /// BOM of a linked model takes a while to make), and twice a second all the same.
    fn schedule_table(&mut self, ctx: &egui::Context, s: Sched) -> Arc<Table> {
        use std::hash::{Hash, Hasher};
        self.ensure_joins();
        let mut h = std::collections::hash_map::DefaultHasher::new();
        let p = &self.proj;
        (s.title(), self.sched_level, is_english(), self.rev, &p.name, p.elements.len(), p.next_id, crate::parts::info_stamp()).hash(&mut h);
        for e in &p.elements {
            (e.id, e.level).hash(&mut h);
        }
        for q in &p.cad_qty {
            (&q.key, &q.item, &q.spec, &q.unit, q.qty.to_bits(), &q.from, q.level, q.qty_source_id, p.quantity_on_hold(q)).hash(&mut h);
        }
        p.example_prices.hash(&mut h);
        for (k, v) in &p.prices {
            (k, v.to_bits()).hash(&mut h);
        }
        for l in &p.levels {
            (&l.name, l.elev.to_bits()).hash(&mut h);
        }
        let stamp = h.finish();
        let id = egui::Id::new("sched_table");
        let now = ctx.input(|i| i.time);
        if let Some((_, _, tb)) = ctx.data(|d| d.get_temp::<(u64, f64, Arc<Table>)>(id)).filter(|c| c.0 == stamp && (0.0..0.5).contains(&(now - c.1))) {
            return tb;
        }
        let tb = Arc::new(build(s, &self.proj, &self.joins, self.sched_level));
        ctx.data_mut(|d| d.insert_temp(id, (stamp, now, tb.clone())));
        tb
    }

    pub fn schedule_window(&mut self, ctx: &egui::Context) {
        let Some(s) = self.schedule else { return };
        let table = self.schedule_table(ctx, s);
        let mut open = true;
        let mut pick: Option<Vec<u64>> = None;
        let mut nwd: Option<String> = None;
        let mut export = false;
        let mut new_s = s;
        let mut level = self.sched_level;
        let mut edits: Vec<(String, f64)> = vec![];
        let mut fill = false;
        let mut clear = false;
        let mut ai = false;
        egui::Window::new(format!("{}: {}", t("집계표", "Schedule"), s.title()))
            .id(egui::Id::new("schedule_window"))
            .open(&mut open)
            // the BOM has prices and amounts too
            .default_size([if s == Sched::Bom { 960.0 } else { 820.0 }, 460.0])
            .default_pos([470.0, 200.0])
            .resizable(true)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    egui::ComboBox::from_id_salt("sched_pick").selected_text(s.title()).width(190.0).show_ui(ui, |ui| {
                        for k in Sched::ALL {
                            ui.selectable_value(&mut new_s, k, k.title());
                        }
                    });
                    let lname = level.map(|l| self.proj.level_name(l)).unwrap_or_else(|| t("모든 레벨", "All levels").into());
                    egui::ComboBox::from_id_salt("sched_level").selected_text(lname).width(110.0).show_ui(ui, |ui| {
                        ui.selectable_value(&mut level, None, t("모든 레벨", "All levels"));
                        for (i, l) in self.proj.levels.iter().enumerate() {
                            ui.selectable_value(&mut level, Some(i), l.name.clone());
                        }
                    });
                    if ui.button(format!("⬇ {}", t("CSV 내보내기", "Export CSV"))).clicked() {
                        export = true;
                    }
                    if s == Sched::Bom
                        && crate::aibom::icon_button(ui, crate::icons::Icon::BomDraft, true, t("BOM 초안", "BOM draft"), false, egui::Vec2::ZERO)
                            .on_hover_text(t("이 물량에 시공 부자재까지 더한 BOM 초안을 바로 작성합니다 (AI 사용 안 함).", "Builds a BOM draft from these quantities plus installation items (no AI)."))
                            .clicked()
                    {
                        ai = true;
                    }
                    ui.label(RichText::new(format!("{} {}", table.rows.len(), t("행", "rows"))).color(theme::TEXT_DIM));
                });
                if table.price_col.is_some() {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(format!("{} {}{}", t("합계 금액", "Total amount"), won(table.amount), t("원", " KRW"))).strong().color(Color32::from_rgb(0x1E, 0x3E, 0x70)));
                        if table.missing > 0 {
                            ui.label(RichText::new(format!("· {} {}", t("단가 없는 행", "rows without a price:"), table.missing)).color(Color32::from_rgb(0xB0, 0x50, 0x10)));
                        }
                        if ui.button(t("예시 단가 채우기", "Fill example prices")).on_hover_text(t("단가가 비어 있는 품목에 참고용 예시 단가를 넣습니다.", "Puts illustrative example prices into items without a price.")).clicked() {
                            fill = true;
                        }
                        if ui.button(t("단가 모두 지우기", "Clear all prices")).clicked() {
                            clear = true;
                        }
                    });
                    ui.label(
                        RichText::new(t(
                            "단가 칸을 끌거나 더블클릭해 숫자를 입력하면 금액이 바로 계산됩니다. 예시 단가는 참고용이니 실제 견적 단가로 바꿔 주세요. 단가는 프로젝트 파일에 함께 저장됩니다.",
                            "Drag or double-click a unit price to type it; amounts update at once. Example prices are only a starting point: replace them with real quotes. Prices are saved with the project.",
                        ))
                        .small()
                        .color(theme::TEXT_DIM),
                    );
                } else {
                    ui.label(RichText::new(t("행을 클릭하면 평면에서 해당 요소가 선택됩니다. 모델을 고치면 표가 바로 갱신됩니다.", "Click a row to select its elements in the plan. The table updates as you edit.")).small().color(theme::TEXT_DIM));
                }
                ui.add_space(2.0);
                egui::ScrollArea::both().auto_shrink([false, false]).show(ui, |ui| {
                    // long names, as models from other programs have, are cut short so that the
                    // quantity, price and amount stay in sight; the whole name shows on hover
                    let caps = if s == Sched::Bom {
                        // measured again only when the window or the list changes size
                        let key = (table.rows.len(), table.headers.len(), ui.available_width().round() as i32, is_english());
                        let id = egui::Id::new("sched_caps");
                        match ui.data(|d| d.get_temp::<(usize, usize, i32, bool, Vec<f32>)>(id)).filter(|c| (c.0, c.1, c.2, c.3) == key) {
                            Some(c) => c.4,
                            None => {
                                let caps = fit_columns(ui, &table);
                                ui.data_mut(|d| d.insert_temp(id, (key.0, key.1, key.2, key.3, caps.clone())));
                                caps
                            }
                        }
                    } else {
                        vec![]
                    };
                    egui::Grid::new("sched_grid").striped(true).min_col_width(56.0).spacing([14.0, 4.0]).show(ui, |ui| {
                        for h in &table.headers {
                            ui.label(RichText::new(*h).strong().color(Color32::from_rgb(0x1E, 0x3E, 0x70)));
                        }
                        ui.end_row();
                        for (ri, r) in table.rows.iter().enumerate() {
                            let selected = !r.ids.is_empty() && r.ids.iter().all(|i| self.sel.contains(i));
                            for (ci, c) in r.cells.iter().enumerate() {
                                if ci == 0 {
                                    if ui.selectable_label(selected, c).clicked() {
                                        pick = Some(r.ids.clone());
                                        nwd = r.price.as_ref().map(|p| p.0.clone()).filter(|k| k.starts_with(crate::nwqty::PRICE));
                                    }
                                } else if Some(ci) == table.price_col && r.price.is_some() {
                                    let key = &r.price.as_ref().unwrap().0;
                                    let example=self.proj.example_prices.contains(key);
                                    let mut v = self.proj.prices.get(key).copied().unwrap_or(0.0);
                                    let resp = ui.add(
                                        egui::DragValue::new(&mut v)
                                            .speed(100.0)
                                            .range(0.0..=1.0e12)
                                            .custom_formatter(|n, _| if n <= 0.0 { "-".to_string() } else if example{format!("{} ({})",won(n),t("예시","Example"))}else { won(n) })
                                            .custom_parser(|s| {
                                                let s: String = s.chars().filter(|c| c.is_ascii_digit() || *c == '.').collect();
                                                if s.is_empty() {
                                                    Some(0.0)
                                                } else {
                                                    s.parse::<f64>().ok()
                                                }
                                            }),
                                    );
                                    let resp = resp.on_hover_text(format!("{} ({})", t("이 품목의 단가", "Unit price of this item"), key));
                                    if resp.changed() {
                                        edits.push((key.clone(), v.max(0.0).round()));
                                    }
                                    let _ = ri;
                                } else if Some(ci) == table.price_col.map(|p| p + 1) {
                                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                        ui.label(RichText::new(c).color(Color32::from_rgb(0x10, 0x20, 0x40)));
                                    });
                                } else if let Some(w) = caps.get(ci).copied().filter(|w| w.is_finite() && c.len() as f32 * 12.0 > *w) {
                                    // (a text of so few bytes fits anyway: no letter is wider)
                                    ui.scope(|ui| {
                                        ui.set_max_width(w);
                                        ui.add(egui::Label::new(c.as_str()).truncate());
                                    });
                                } else {
                                    ui.label(c);
                                }
                            }
                            ui.end_row();
                        }
                        if let Some(tt) = &table.totals {
                            for (ci, c) in tt.iter().enumerate() {
                                if Some(ci) == table.price_col.map(|p| p + 1) {
                                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                        ui.label(RichText::new(c).strong());
                                    });
                                } else {
                                    ui.label(RichText::new(c).strong());
                                }
                            }
                            ui.end_row();
                        }
                    });
                });
            });
        if !open {
            self.schedule = None;
        }
        if new_s != s {
            self.schedule = Some(new_s);
        }
        self.sched_level = level;
        if ai {
            if self.proj.bom_draft.is_none() {
                self.aibom.level = level;
            }
            self.open_bom_draft();
        }
        for (k, v) in edits {
            self.proj.example_prices.remove(&k);
            if v > 0.0 {
                self.proj.prices.insert(k, v);
            } else {
                self.proj.prices.remove(&k);
            }
            self.dirty = true;
        }
        if fill {
            let n = self.fill_example_prices();
            self.status = format!("{} {}", n, t("개 품목에 예시 단가를 넣었습니다. 실제 단가로 고쳐 주세요.", "items got example prices. Replace them with real prices."));
        }
        if clear && self.confirm(t("모든 단가를 지울까요?", "Clear all unit prices?")) {
            self.proj.prices.clear();
            self.proj.example_prices.clear();
            self.dirty = true;
            self.status = t("단가를 모두 지웠습니다.", "All unit prices cleared.").into();
        }
        if pick.as_ref().map_or(false, |p| p.is_empty()) {
            // counted in something linked: there is nothing to select in the project itself
            match nwd {
                Some(k) => self.nwd_from_bom(&k),
                None => self.open_cad_qty(1),
            }
        } else if let Some(ids) = pick {
            self.sel = ids.iter().copied().collect();
            // switch plan to the level of the first element if needed
            if let Some(e) = ids.first().and_then(|i| self.proj.get(*i)) {
                let lvl = e.level;
                if lvl != self.level() {
                    if let Some(vi) = self.proj.views.iter().position(|v| v.level == lvl && v.disc == self.view().disc && v.ceiling == self.view().ceiling) {
                        self.cur_view = vi;
                    }
                }
            }
            self.status = format!("{} {}", self.sel.len(), t("개 요소가 선택되었습니다.", "elements selected."));
        }
        if export {
            self.export_csv(s);
        }
    }

    /// Put example prices into items that have none. Returns how many were added.
    pub fn fill_example_prices(&mut self) -> usize {
        let ex = example_prices_for(&self.proj);
        let mut n = 0;
        for (k, v) in ex {
            if !self.proj.prices.contains_key(&k) {
                self.proj.example_prices.insert(k.clone());
                self.proj.prices.insert(k, v);
                n += 1;
            }
        }
        if n > 0 {
            self.dirty = true;
        }
        n
    }
}
