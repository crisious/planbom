//! Reading AutoCAD drawings (DWG and DXF) as a background ("underlay") for the plan.
//!
//! Both readers produce a [`RawDrawing`] (entities, layers and block definitions in
//! drawing units). [`flatten`] then expands block references, tessellates curves and
//! resolves colours into simple polylines and text that the plan view can draw.

pub mod dwg;
pub mod dxf;
pub mod symbols;
pub mod walls;

#[cfg(test)]
mod houses;

use std::collections::HashMap;

/// What a layer or symbol is for, judged by its name (AIA codes, English or Korean).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LayerRole {
    #[default]
    Other,
    Wall,
    Door,
    Window,
    Column,
    Duct,
    Terminal,
    Pipe,
    Sprinkler,
    Tray,
    Light,
    Panel,
    Equip,
    Room,
    /// dimensions, title blocks, furniture, grids: nothing to order
    Note,
}

pub fn layer_role(name: &str) -> LayerRole {
    use LayerRole::*;
    let up = name.to_uppercase();
    // whole words ("A-WALL-FULL" -> A, WALL, FULL)
    let words: Vec<&str> = up.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect();
    let word = |list: &[&str]| words.iter().any(|w| list.contains(w));
    let has = |list: &[&str]| list.iter().any(|k| up.contains(k));
    let table: [(LayerRole, &[&str], &[&str]); 14] = [
        (Note, &["DIM", "DIMS", "ANNO", "HATCH", "PATT", "TITLE", "TTLB", "FRAME", "BORDER", "DEFPOINTS", "NPLT", "FURN", "GRID", "AXIS", "SYMB"], &["DIMENSION", "치수", "도곽", "표제", "가구", "해치", "중심선", "BLATTRAHMEN", "PLANKOPF"]),
        (Sprinkler, &["SP", "SPKL", "SPRN", "SPK", "HEAD"], &["SPRINK", "스프링", "헤드"]),
        (Terminal, &["DIFF", "SAD", "RAG", "EAG", "SAG", "GRD", "CDFF"], &["DIFFUS", "GRILL", "REGISTER", "디퓨", "그릴", "취출", "흡입구", "TERMINAL"]),
        (Light, &["LITE", "LGHT", "LUM", "LAMP", "LED", "LTG"], &["LIGHT", "LUMIN", "조명", "등기구", "형광등", "다운라이트"]),
        (Tray, &["TRAY", "CABL", "RACE"], &["CABLE", "트레이"]),
        (Duct, &["DUCT", "HVAC"], &["DUCT", "덕트"]),
        (Pipe, &["PIPE", "PIPING", "CWS", "CWR", "HWS", "HWR", "CHWS", "CHWR", "DOMW", "SANR", "PLBG"], &["PIPE", "배관", "급수", "급탕", "오수", "배수", "소화"]),
        (Panel, &["PANL", "PNL", "LP", "MCC", "EP"], &["PANEL", "분전반", "배전반"]),
        (Equip, &["EQPM", "EQUIP", "AHU", "FCU", "PUMP", "FAN", "CHLR", "BOIL"], &["EQUIPMENT", "장비", "공조기", "펌프", "송풍기", "냉동기", "보일러"]),
        (Column, &["COL", "COLS", "COLN"], &["COLUMN", "기둥"]),
        (Door, &["DOOR", "DOORS", "DR", "OPEN", "OPNG", "OPENING", "OPENINGS"], &["DOOR", "도어", "문틀", "출입문", "개구부"]),
        (Window, &["GLAZ", "WIND", "WIN", "WDW", "WINDOW"], &["WINDOW", "GLASS", "GLAZ", "창"]),
        (Wall, &["WALL", "WALLS", "WA"], &["WALL", "벽", "WAND", "MUR"]),
        (Room, &["ROOM", "AREA", "IDEN", "SPACE"], &["ROOM", "실명", "면적"]),
    ];
    for (role, exact, part) in table {
        if word(exact) || has(part) {
            // "WALL-DIMS" is about dimensions, but "ANNO" inside a longer name is not decisive
            return role;
        }
    }
    if words.contains(&"문") {
        return Door;
    }
    Other
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Color {
    ByLayer,
    ByBlock,
    Aci(u8),
    Rgb(u8, u8, u8),
}

#[derive(Clone, Debug)]
pub enum Ent {
    Line([f64; 2], [f64; 2]),
    /// Polyline; `bulges[i]` bends the segment from point i to i+1.
    Poly { pts: Vec<[f64; 2]>, bulges: Vec<f64>, closed: bool },
    /// Angles in radians, counter-clockwise from `a0` to `a1`.
    Arc { c: [f64; 2], r: f64, a0: f64, a1: f64 },
    Circle { c: [f64; 2], r: f64 },
    Ellipse { c: [f64; 2], major: [f64; 2], ratio: f64, t0: f64, t1: f64 },
    Spline { degree: usize, knots: Vec<f64>, ctrl: Vec<[f64; 2]>, weights: Vec<f64>, fit: Vec<[f64; 2]>, closed: bool },
    /// ha: 0 left, 1 centre, 2 right · va: 0 baseline, 1 bottom, 2 middle, 3 top
    Text { p: [f64; 2], h: f64, rot: f64, s: String, ha: u8, va: u8 },
    Insert { block: String, p: [f64; 2], sx: f64, sy: f64, rot: f64, cols: u32, rows: u32, dx: f64, dy: f64 },
}

#[derive(Clone, Debug)]
pub struct RawEnt {
    pub ent: Ent,
    pub layer: String,
    pub color: Color,
    /// Object coordinate system points down (extrusion -Z): mirror X.
    pub flip: bool,
    /// Annotation or fill (leaders, solids, faces): drawn, but never measured.
    pub aux: bool,
}

#[derive(Clone, Debug)]
pub struct RawLayer {
    pub name: String,
    pub color: Color,
    pub on: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Block {
    pub name: String,
    pub base: [f64; 2],
    pub ents: Vec<RawEnt>,
}

#[derive(Clone, Debug, Default)]
pub struct RawDrawing {
    pub version: String,
    /// layer key -> layer (key is the name for DXF, the handle for DWG)
    pub layers: HashMap<String, RawLayer>,
    pub model: Vec<RawEnt>,
    pub blocks: HashMap<String, Block>,
    pub insunits: Option<u16>,
    /// LUNITS: 2 decimal, 3 engineering and 4 architectural (feet and inches), …
    pub lunits: Option<u16>,
    /// MEASUREMENT: metric (true) or imperial (false) settings
    pub metric: Option<bool>,
    /// reader statistics, for testing
    pub info: String,
}

#[derive(Clone, Debug)]
pub enum CadError {
    Io(String),
    Version(String),
    NotCad,
    Empty,
    Broken(String),
}

impl CadError {
    pub fn text(&self, ko: bool) -> String {
        use CadError::*;
        match self {
            Io(e) => if ko { format!("파일을 열 수 없습니다: {e}") } else { format!("Cannot open the file: {e}") },
            Version(v) => if ko {
                format!("지원하지 않는 DWG 버전입니다 ({v}). CAD에서 2018 이하 형식(R13~2018) DWG나 DXF로 저장한 뒤 불러와 주세요.")
            } else {
                format!("Unsupported DWG version ({v}). Save the drawing as an R13–2018 DWG or as DXF in your CAD program.")
            },
            NotCad => if ko { "DWG/DXF 도면 파일이 아닙니다.".into() } else { "This is not a DWG/DXF drawing.".into() },
            Empty => if ko { "도면의 모형 공간에 그릴 내용이 없습니다.".into() } else { "The drawing's model space is empty.".into() },
            Broken(e) => if ko { format!("도면 파일을 해석하지 못했습니다 ({e}).") } else { format!("Could not decode the drawing ({e}).") },
        }
    }
}

/// AutoCAD release name for an `ACxxxx` version string.
pub fn release_name(ac: &str) -> String {
    match ac {
        "AC1009" => "R12",
        "AC1012" => "R13",
        "AC1014" => "R14",
        "AC1015" => "2000",
        "AC1018" => "2004",
        "AC1021" => "2007",
        "AC1024" => "2010",
        "AC1027" => "2013",
        "AC1032" => "2018",
        _ => ac,
    }
    .to_string()
}

/// Where a single-line text sits: (point, horizontal 0..2, vertical 0..3) from the
/// insertion point, alignment point and the DXF/DWG justification codes.
pub fn text_place(ins: [f64; 2], aln: [f64; 2], ha: i64, va: i64) -> ([f64; 2], u8, u8) {
    match ha {
        3 | 5 => (ins, 0, 0),
        4 => (aln, 1, 2),
        _ if ha == 0 && va == 0 => (ins, 0, 0),
        _ => (aln, ha.clamp(0, 2) as u8, va.clamp(0, 3) as u8),
    }
}

/// Drop repeated corner points (solids and faces repeat the last corner for triangles).
pub fn dedup(mut pts: Vec<[f64; 2]>) -> Vec<[f64; 2]> {
    pts.dedup_by(|a, b| (a[0] - b[0]).abs() < 1e-12 && (a[1] - b[1]).abs() < 1e-12);
    if pts.len() > 2 {
        let (a, b) = (pts[0], pts[pts.len() - 1]);
        if (a[0] - b[0]).abs() < 1e-12 && (a[1] - b[1]).abs() < 1e-12 {
            pts.pop();
        }
    }
    pts
}

// ---------------------------------------------------------------------------
// flattened result
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
pub struct CadLayer {
    pub name: String,
    pub color: [u8; 3],
    pub on: bool,
}

#[derive(Clone, Debug)]
pub struct Prim {
    pub pts: Vec<[f64; 2]>,
    pub closed: bool,
    pub layer: u32,
    pub color: [u8; 3],
    /// Snap corners: `None` = every point is a real corner (straight segments);
    /// `Some(list)` = only these point indices (curves, polylines with arcs).
    pub corners: Option<Vec<u32>>,
    /// Centre of a circle, arc or ellipse.
    pub center: Option<[f64; 2]>,
    pub shape: Shape,
    /// True length (arcs exactly, not along the drawn chords).
    pub len: f64,
    /// Radius of a full circle, else 0.
    pub r: f64,
    /// Block reference it belongs to (index into `inserts`), [`NO_INS`] = none.
    pub ins: u32,
}

pub const NO_INS: u32 = u32::MAX;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Shape {
    Line,
    Poly,
    Arc,
    Circle,
    Curve,
    /// leaders, fills: drawn, but never measured
    Aux,
}

/// A placed block reference: a symbol, or a group of other things.
#[derive(Clone, Debug)]
pub struct CadIns {
    pub name: String,
    pub layer: u32,
    pub p: [f64; 2],
    /// direction of the block's X axis, radians
    pub rot: f64,
    /// surrounding block reference (index), [`NO_INS`] = none
    pub parent: u32,
    pub lo: [f64; 2],
    pub hi: [f64; 2],
}

#[derive(Clone, Debug)]
pub struct PText {
    pub p: [f64; 2],
    pub h: f64,
    pub rot: f64,
    pub s: String,
    pub ha: u8,
    pub va: u8,
    pub layer: u32,
    pub color: [u8; 3],
    /// Block reference it belongs to, [`NO_INS`] = none.
    pub ins: u32,
}

/// How long one drawing unit is, and where that came from.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Unit {
    pub mm: f64,
    /// the file says so
    pub from_file: bool,
    /// the file says this many millimetres, but the drawing would be a wrong size
    pub file_says: Option<f64>,
}

impl Default for Unit {
    fn default() -> Self {
        Unit { mm: 1.0, from_file: false, file_says: None }
    }
}

#[derive(Clone, Debug, Default)]
pub struct CadDrawing {
    pub version: String,
    pub layers: Vec<CadLayer>,
    pub prims: Vec<Prim>,
    pub texts: Vec<PText>,
    pub inserts: Vec<CadIns>,
    pub lo: [f64; 2],
    pub hi: [f64; 2],
    pub insunits: Option<u16>,
    pub lunits: Option<u16>,
    pub metric: Option<bool>,
    pub unit: Unit,
    /// Drawn on a sheet of this size ("A2"): lengths are paper millimetres.
    pub paper: Option<&'static str>,
    pub truncated: bool,
}

impl CadDrawing {
    pub fn segment_count(&self) -> usize {
        self.prims.iter().map(|p| p.pts.len().saturating_sub(1) + p.closed as usize).sum()
    }
    /// Millimetres per drawing unit from the file's unit setting, if it has one.
    fn file_unit(&self) -> Option<f64> {
        match self.insunits? {
            1 => Some(25.4),
            2 | 21 => Some(304.8),
            4 => Some(1.0),
            5 => Some(10.0),
            6 => Some(1000.0),
            10 => Some(914.4),
            14 => Some(100.0),
            _ => None,
        }
    }
    pub fn size(&self) -> [f64; 2] {
        [(self.hi[0] - self.lo[0]).max(0.0), (self.hi[1] - self.lo[1]).max(0.0)]
    }

    /// Decide what one drawing unit means.
    ///
    /// Many real drawings carry no unit, or the wrong one (a metric plan started from an
    /// inch template). So the file's setting is checked against the lettering: writing on
    /// a drawing is always readable in print, and dimensions are written as 3600, 3.60 or 12'-6".
    fn find_unit(&mut self) {
        let mut hs: Vec<f64> = self.texts.iter().map(|t| t.h).filter(|h| h.is_finite() && *h > 0.0).collect();
        hs.sort_by(|a, b| a.total_cmp(b));
        let letter = if hs.len() >= 3 { Some(hs[hs.len() / 2]) } else { None };
        // how lengths are written: feet and inches, whole millimetres, metres with decimals
        let (mut feet, mut whole, mut metres) = (0, 0, 0);
        for t in &self.texts {
            match written_length(&t.s) {
                Some(Written::Feet) => feet += 1,
                Some(Written::Whole) => whole += 1,
                Some(Written::Decimal) => metres += 1,
                None => {}
            }
        }
        let size = self.size();
        let big = size[0].max(size[1]);
        self.paper = self.sheet();
        let imperial = (matches!(self.lunits, Some(3 | 4)) && whole < 3) || (feet >= 3 && feet > whole);
        let far = self.lo[0].abs().max(self.lo[1].abs()) > big * 20.0;
        let guess = if imperial {
            match letter {
                Some(h) if h < 2.0 && !matches!(self.lunits, Some(3 | 4)) => 304.8,
                _ => 25.4,
            }
        } else if self.paper.is_some() {
            1.0
        } else {
            match letter {
                Some(h) if h < 1.2 => 1000.0,
                // site plans: survey coordinates are always metres
                Some(h) if h < 10.0 && big < 1500.0 && far => 1000.0,
                Some(_) => 1.0,
                None if big < 1500.0 => 1000.0,
                None => 1.0,
            }
        };
        let fits = |u: f64| {
            if let Some(h) = letter {
                if !(0.3..=1600.0).contains(&(h * u)) {
                    return false;
                }
            } else if big * u > 2.0e7 || big * u < 5.0 {
                return false;
            }
            let inch = u == 25.4 || u == 304.8;
            !(inch && feet == 0 && (whole >= 3 || metres >= 3))
        };
        self.unit = match self.file_unit() {
            Some(u) if fits(u) => Unit { mm: u, from_file: true, file_says: None },
            Some(u) if (u - guess).abs() > 1e-9 => Unit { mm: guess, from_file: false, file_says: Some(u) },
            _ => Unit { mm: guess, from_file: false, file_says: None },
        };
    }

    /// ISO sheet that frames the drawing, in paper millimetres.
    fn sheet(&self) -> Option<&'static str> {
        const SHEETS: [(&str, f64, f64); 5] = [("A0", 1189.0, 841.0), ("A1", 841.0, 594.0), ("A2", 594.0, 420.0), ("A3", 420.0, 297.0), ("A4", 297.0, 210.0)];
        let fit = |w: f64, h: f64| {
            let (l, s) = (w.max(h), w.min(h));
            SHEETS.iter().find(|q| (l - q.1).abs() < q.1 * 0.012 && (s - q.2).abs() < q.2 * 0.012).map(|q| q.0)
        };
        let size = self.size();
        if let Some(n) = fit(size[0], size[1]) {
            return Some(n);
        }
        if size[0].max(size[1]) > 1600.0 {
            return None;
        }
        // a frame inside, when notes or a cut mark stick out
        self.prims.iter().filter(|p| p.closed && p.pts.len() == 4).find_map(|p| {
            let (lo, hi) = bounds(&p.pts);
            let (w, h) = (hi[0] - lo[0], hi[1] - lo[1]);
            if w * h > size[0] * size[1] * 0.6 { fit(w, h) } else { None }
        })
    }
}

/// Lowest and highest corner of some points.
pub fn bounds(pts: &[[f64; 2]]) -> ([f64; 2], [f64; 2]) {
    let (mut lo, mut hi) = ([f64::MAX; 2], [f64::MIN; 2]);
    for q in pts {
        lo = [lo[0].min(q[0]), lo[1].min(q[1])];
        hi = [hi[0].max(q[0]), hi[1].max(q[1])];
    }
    (lo, hi)
}

enum Written {
    /// 12'-6"
    Feet,
    /// 3600 or 3,600
    Whole,
    /// 3.60
    Decimal,
}

/// Is a text a written length, and in which style?
fn written_length(s: &str) -> Option<Written> {
    let s = s.trim();
    if s.len() > 24 || !s.starts_with(|c: char| c.is_ascii_digit()) {
        return None;
    }
    let c: Vec<char> = s.chars().collect();
    if c.windows(2).any(|w| w[0].is_ascii_digit() && matches!(w[1], '\'' | '"' | '′' | '″' | '’' | '”')) {
        return Some(Written::Feet);
    }
    let plain: String = c.iter().filter(|c| **c != ',').collect();
    if let Ok(n) = plain.parse::<u32>() {
        return (300..=200_000).contains(&n).then_some(Written::Whole);
    }
    let (a, b) = plain.split_once('.')?;
    let digits = |x: &str| !x.is_empty() && x.bytes().all(|b| b.is_ascii_digit());
    (digits(a) && digits(b) && a.len() <= 3 && (2..=3).contains(&b.len())).then_some(Written::Decimal)
}

/// Is a text only a measure: "3600", "12'-6\"", "400 cm", "24.5 m²", "2%"?
pub fn is_measure(s: &str) -> bool {
    let s = s.trim();
    if written_length(s).is_some() {
        return true;
    }
    let num = s.trim_start_matches(['+', '-', '±', '=', '≈', '~', ' ']);
    let end = num.find(|c: char| !(c.is_ascii_digit() || matches!(c, '.' | ',' | ' '))).unwrap_or(num.len());
    if !num[..end].contains(|c: char| c.is_ascii_digit()) {
        return false;
    }
    let unit = num[end..].trim().to_lowercase();
    matches!(unit.as_str(), "" | "mm" | "cm" | "m" | "m2" | "m²" | "㎡" | "sqm" | "m3" | "m³" | "ft" | "in" | "sf" | "sq ft" | "sq.ft" | "sq. ft." | "%" | "°" | "평" | "x" | "×")
}

/// Load a DWG or DXF file.
pub fn load(path: &std::path::Path) -> Result<CadDrawing, CadError> {
    let data = std::fs::read(path).map_err(|e| CadError::Io(e.to_string()))?;
    load_bytes(&data)
}

/// Read a DWG or DXF drawing from its bytes.
pub fn load_bytes(data: &[u8]) -> Result<CadDrawing, CadError> {
    let raw = parse(data)?;
    let d = flatten(&raw);
    if d.prims.is_empty() && d.texts.is_empty() {
        return Err(CadError::Empty);
    }
    Ok(d)
}

pub fn parse(data: &[u8]) -> Result<RawDrawing, CadError> {
    if data.len() >= 6 && data.starts_with(b"AC10") {
        dwg::read(data)
    } else {
        dxf::read(data)
    }
}

/// Decode code-page text from older files: UTF-8 if valid, else Korean (CP949), else Windows-1252.
pub fn decode_text(b: &[u8]) -> String {
    if b.is_ascii() {
        return String::from_utf8_lossy(b).into_owned();
    }
    if let Ok(s) = std::str::from_utf8(b) {
        return s.to_string();
    }
    let (s, _, bad) = encoding_rs::EUC_KR.decode(b);
    if !bad {
        return s.into_owned();
    }
    encoding_rs::WINDOWS_1252.decode(b).0.into_owned()
}

/// Remove MTEXT formatting codes and translate special characters.
pub fn clean_text(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let c: Vec<char> = s.chars().collect();
    let mut i = 0;
    while i < c.len() {
        let ch = c[i];
        if ch == '\\' && i + 1 < c.len() {
            let n = c[i + 1];
            match n {
                'P' | 'X' => {
                    out.push('\n');
                    i += 2;
                }
                '~' => {
                    out.push(' ');
                    i += 2;
                }
                '\\' | '{' | '}' => {
                    out.push(n);
                    i += 2;
                }
                'U' if i + 6 < c.len() && c[i + 2] == '+' => {
                    let hex: String = c[i + 3..i + 7].iter().collect();
                    if let Some(ch) = u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32) {
                        out.push(ch);
                        i += 7;
                    } else {
                        i += 2;
                    }
                }
                'M' if i + 7 < c.len() && c[i + 2] == '+' => {
                    // \M+nXXXX: a double-byte character in code page n
                    let hex: String = c[i + 4..i + 8].iter().collect();
                    let enc = match c[i + 3] {
                        '1' => Some(encoding_rs::SHIFT_JIS),
                        '2' => Some(encoding_rs::BIG5),
                        '3' | '4' => Some(encoding_rs::EUC_KR),
                        '5' => Some(encoding_rs::GBK),
                        _ => None,
                    };
                    match (u16::from_str_radix(&hex, 16).ok(), enc) {
                        (Some(v), Some(enc)) => {
                            out.push_str(&enc.decode(&v.to_be_bytes()).0);
                            i += 8;
                        }
                        _ => i += 2,
                    }
                }
                'L' | 'l' | 'O' | 'o' | 'K' | 'k' => i += 2,
                'S' => {
                    // stacked text a^b or a/b: show as a/b
                    let mut j = i + 2;
                    while j < c.len() && c[j] != ';' {
                        out.push(if c[j] == '^' || c[j] == '#' { '/' } else { c[j] });
                        j += 1;
                    }
                    i = j + 1;
                }
                'f' | 'F' | 'H' | 'W' | 'Q' | 'T' | 'A' | 'C' | 'c' | 'p' => {
                    let mut j = i + 2;
                    while j < c.len() && c[j] != ';' {
                        j += 1;
                    }
                    i = j + 1;
                }
                _ => {
                    out.push(n);
                    i += 2;
                }
            }
        } else if ch == '{' || ch == '}' {
            i += 1;
        } else if ch == '%' && i + 2 < c.len() && c[i + 1] == '%' {
            match c[i + 2].to_ascii_lowercase() {
                'c' => out.push('Ø'),
                'd' => out.push('°'),
                'p' => out.push('±'),
                '%' => out.push('%'),
                _ => {}
            }
            i += 3;
        } else {
            out.push(ch);
            i += 1;
        }
    }
    out.trim_end().to_string()
}

/// AutoCAD Color Index to RGB.
pub fn aci_rgb(i: u8) -> [u8; 3] {
    match i {
        1 => [255, 0, 0],
        2 => [255, 255, 0],
        3 => [0, 255, 0],
        4 => [0, 255, 255],
        5 => [0, 0, 255],
        6 => [255, 0, 255],
        7 | 0 => [0, 0, 0],
        8 => [128, 128, 128],
        9 => [192, 192, 192],
        250..=255 => {
            let g = [51u8, 91, 132, 173, 214, 255][(i - 250) as usize];
            [g, g, g]
        }
        _ => {
            let k = (i - 10) as u32;
            let hue = (k / 10) as f32 * 15.0;
            let var = k % 10;
            let v = [1.0, 1.0, 0.8, 0.8, 0.6, 0.6, 0.5, 0.5, 0.3, 0.3][var as usize];
            let s = if var % 2 == 0 { 1.0 } else { 0.5 };
            hsv(hue, s, v)
        }
    }
}

fn hsv(h: f32, s: f32, v: f32) -> [u8; 3] {
    let c = v * s;
    let x = c * (1.0 - ((h / 60.0) % 2.0 - 1.0).abs());
    let m = v - c;
    let (r, g, b) = match (h / 60.0) as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    [((r + m) * 255.0) as u8, ((g + m) * 255.0) as u8, ((b + m) * 255.0) as u8]
}

// ---------------------------------------------------------------------------
// flattening
// ---------------------------------------------------------------------------

/// 2D affine transform: x' = a x + c y + e, y' = b x + d y + f
#[derive(Clone, Copy, Debug)]
pub struct Xf {
    pub a: f64,
    pub b: f64,
    pub c: f64,
    pub d: f64,
    pub e: f64,
    pub f: f64,
}

impl Xf {
    pub const ID: Xf = Xf { a: 1.0, b: 0.0, c: 0.0, d: 1.0, e: 0.0, f: 0.0 };
    pub fn apply(&self, p: [f64; 2]) -> [f64; 2] {
        [self.a * p[0] + self.c * p[1] + self.e, self.b * p[0] + self.d * p[1] + self.f]
    }
    pub fn mul(&self, o: &Xf) -> Xf {
        Xf {
            a: self.a * o.a + self.c * o.b,
            b: self.b * o.a + self.d * o.b,
            c: self.a * o.c + self.c * o.d,
            d: self.b * o.c + self.d * o.d,
            e: self.a * o.e + self.c * o.f + self.e,
            f: self.b * o.e + self.d * o.f + self.f,
        }
    }
    pub fn translate(x: f64, y: f64) -> Xf {
        Xf { e: x, f: y, ..Xf::ID }
    }
    pub fn rotate(r: f64) -> Xf {
        let (s, c) = r.sin_cos();
        Xf { a: c, b: s, c: -s, d: c, e: 0.0, f: 0.0 }
    }
    pub fn scale(sx: f64, sy: f64) -> Xf {
        Xf { a: sx, d: sy, ..Xf::ID }
    }
    fn mirror_x() -> Xf {
        Xf { a: -1.0, ..Xf::ID }
    }
    /// The scale factor, if it is the same in every direction.
    fn uniform(&self) -> Option<f64> {
        let sx = self.a.hypot(self.b);
        let sy = self.c.hypot(self.d);
        let skew = self.a * self.c + self.b * self.d;
        ((sx - sy).abs() <= 1e-6 * sx.max(sy) && skew.abs() <= 1e-6 * sx * sy).then_some(sx)
    }
}

/// Counter-clockwise angle from `a0` to `a1`, above 0 and at most a full turn.
fn sweep(a0: f64, a1: f64) -> f64 {
    let s = (a1 - a0).rem_euclid(std::f64::consts::TAU);
    if s < 1e-9 {
        std::f64::consts::TAU
    } else {
        s
    }
}

/// Length of a polyline along its points.
pub fn path_len(pts: &[[f64; 2]], closed: bool) -> f64 {
    let d = |a: [f64; 2], b: [f64; 2]| (a[0] - b[0]).hypot(a[1] - b[1]);
    let open: f64 = pts.windows(2).map(|w| d(w[0], w[1])).sum();
    match (closed, pts.first(), pts.last()) {
        (true, Some(a), Some(b)) => open + d(*b, *a),
        _ => open,
    }
}

/// Area inside a closed line.
pub fn area(pts: &[[f64; 2]]) -> f64 {
    let n = pts.len();
    if n < 3 {
        return 0.0;
    }
    // relative to the first point: survey coordinates are huge numbers
    let o = pts[0];
    let s: f64 = (0..n)
        .map(|i| {
            let (a, b) = (pts[i], pts[(i + 1) % n]);
            (a[0] - o[0]) * (b[1] - o[1]) - (b[0] - o[0]) * (a[1] - o[1])
        })
        .sum();
    (s * 0.5).abs()
}

fn arc_points(c: [f64; 2], r: f64, a0: f64, a1: f64, out: &mut Vec<[f64; 2]>) {
    let sweep = sweep(a0, a1);
    let n = ((sweep / (std::f64::consts::PI / 36.0)).ceil() as usize).clamp(2, 144);
    for i in 0..=n {
        let a = a0 + sweep * i as f64 / n as f64;
        out.push([c[0] + r * a.cos(), c[1] + r * a.sin()]);
    }
}

/// Points along a polyline segment with a bulge (tangent of a quarter of the arc angle).
fn bulge_points(p0: [f64; 2], p1: [f64; 2], bulge: f64, out: &mut Vec<[f64; 2]>) {
    if bulge.abs() < 1e-9 {
        out.push(p1);
        return;
    }
    let th = 4.0 * bulge.atan();
    let dx = p1[0] - p0[0];
    let dy = p1[1] - p0[1];
    let chord = (dx * dx + dy * dy).sqrt();
    if chord < 1e-12 {
        out.push(p1);
        return;
    }
    let r = chord / (2.0 * (th / 2.0).sin());
    // centre: from the chord midpoint along the left normal
    let mx = (p0[0] + p1[0]) * 0.5;
    let my = (p0[1] + p1[1]) * 0.5;
    let h = r * (th / 2.0).cos();
    let (nx, ny) = (-dy / chord, dx / chord);
    let c = [mx + nx * h, my + ny * h];
    let a0 = (p0[1] - c[1]).atan2(p0[0] - c[0]);
    let n = ((th.abs() / (std::f64::consts::PI / 36.0)).ceil() as usize).clamp(2, 144);
    for i in 1..=n {
        let a = a0 + th * i as f64 / n as f64;
        out.push([c[0] + r.abs() * a.cos(), c[1] + r.abs() * a.sin()]);
    }
    if let Some(l) = out.last_mut() {
        *l = p1;
    }
}

fn spline_points(degree: usize, knots: &[f64], ctrl: &[[f64; 2]], weights: &[f64], fit: &[[f64; 2]]) -> Vec<[f64; 2]> {
    let n = ctrl.len();
    if n < 2 || degree == 0 || knots.len() < n + degree + 1 {
        return if fit.len() >= 2 { fit.to_vec() } else { ctrl.to_vec() };
    }
    let p = degree;
    let w = |i: usize| if weights.len() == n { weights[i] } else { 1.0 };
    let t0 = knots[p];
    let t1 = knots[n];
    let steps = (n * 8).clamp(8, 400);
    let mut out = Vec::with_capacity(steps + 1);
    for s in 0..=steps {
        let t = t0 + (t1 - t0) * s as f64 / steps as f64;
        // find span
        let mut k = p;
        while k < n - 1 && t >= knots[k + 1] {
            k += 1;
        }
        // de Boor with homogeneous coordinates
        let mut d: Vec<[f64; 3]> = (0..=p)
            .map(|j| {
                let i = (k + j).saturating_sub(p).min(n - 1);
                let wi = w(i);
                [ctrl[i][0] * wi, ctrl[i][1] * wi, wi]
            })
            .collect();
        for r in 1..=p {
            for j in (r..=p).rev() {
                let i = k + j - p;
                let den = knots[(i + p + 1 - r).min(knots.len() - 1)] - knots[i.min(knots.len() - 1)];
                let a = if den.abs() < 1e-12 { 0.0 } else { (t - knots[i]) / den };
                for q in 0..3 {
                    d[j][q] = (1.0 - a) * d[j - 1][q] + a * d[j][q];
                }
            }
        }
        let h = d[p];
        if h[2].abs() > 1e-12 {
            out.push([h[0] / h[2], h[1] / h[2]]);
        }
    }
    out
}

struct Flat<'a> {
    raw: &'a RawDrawing,
    out: CadDrawing,
    layer_ix: HashMap<String, u32>,
    budget: usize,
}

impl<'a> Flat<'a> {
    fn layer(&mut self, key: &str) -> u32 {
        if let Some(i) = self.layer_ix.get(key) {
            return *i;
        }
        let (name, color, on) = match self.raw.layers.get(key) {
            Some(l) => (l.name.clone(), l.color, l.on),
            None => (if key.starts_with('#') { "0".to_string() } else { key.to_string() }, Color::Aci(7), true),
        };
        // layers with the same name (DWG handles) share one entry
        if let Some(i) = self.out.layers.iter().position(|l| l.name.eq_ignore_ascii_case(&name)) {
            self.layer_ix.insert(key.to_string(), i as u32);
            return i as u32;
        }
        let rgb = match color {
            Color::Rgb(r, g, b) => [r, g, b],
            Color::Aci(i) => aci_rgb(i),
            _ => [0, 0, 0],
        };
        self.out.layers.push(CadLayer { name, color: rgb, on });
        let i = (self.out.layers.len() - 1) as u32;
        self.layer_ix.insert(key.to_string(), i);
        i
    }

    fn is_layer_zero(&self, key: &str) -> bool {
        match self.raw.layers.get(key) {
            Some(l) => l.name == "0",
            None => key == "0",
        }
    }

    fn emit(&mut self, ents: &[RawEnt], xf: Xf, parent: Option<(u32, [u8; 3])>, depth: u32, ins: u32) {
        for re in ents {
            if self.budget == 0 {
                self.out.truncated = true;
                return;
            }
            let layer = match parent {
                Some((pl, _)) if self.is_layer_zero(&re.layer) => pl,
                _ => self.layer(&re.layer),
            };
            let color = match re.color {
                Color::ByLayer => self.out.layers[layer as usize].color,
                Color::ByBlock => parent.map(|p| p.1).unwrap_or([0, 0, 0]),
                Color::Aci(i) => aci_rgb(i),
                Color::Rgb(r, g, b) => [r, g, b],
            };
            let xf = if re.flip { xf.mul(&Xf::mirror_x()) } else { xf };
            let mut pts: Vec<[f64; 2]> = vec![];
            let mut closed = false;
            let mut corners: Option<Vec<u32>> = None;
            let mut center: Option<[f64; 2]> = None;
            let mut shape = Shape::Poly;
            let mut radius = 0.0;
            // length in the entity's own units, where the drawn points only approximate it
            let mut exact: Option<f64> = None;
            match &re.ent {
                Ent::Line(a, b) => {
                    pts.push(*a);
                    pts.push(*b);
                    shape = Shape::Line;
                }
                Ent::Poly { pts: p, bulges, closed: cl } => {
                    if p.is_empty() {
                        continue;
                    }
                    closed = *cl;
                    pts.push(p[0]);
                    let n = p.len();
                    let segs = if *cl { n } else { n - 1 };
                    let curved = bulges.iter().any(|b| b.abs() > 1e-9);
                    let mut cs = vec![0u32];
                    let mut sum = 0.0;
                    for i in 0..segs {
                        let b = bulges.get(i).copied().unwrap_or(0.0);
                        let q = p[(i + 1) % n];
                        let half = 2.0 * b.abs().atan();
                        let chord = (q[0] - p[i][0]).hypot(q[1] - p[i][1]);
                        sum += if half > 1e-9 { chord * half / half.sin() } else { chord };
                        bulge_points(p[i], q, b, &mut pts);
                        cs.push(pts.len() as u32 - 1);
                    }
                    if *cl && pts.len() > 1 {
                        pts.pop();
                        cs.pop();
                    }
                    if curved {
                        corners = Some(cs);
                        exact = Some(sum);
                    }
                }
                Ent::Arc { c, r, a0, a1 } => {
                    arc_points(*c, *r, *a0, *a1, &mut pts);
                    corners = Some(vec![0, pts.len() as u32 - 1]);
                    center = Some(*c);
                    shape = Shape::Arc;
                    exact = Some(r.abs() * sweep(*a0, *a1));
                }
                Ent::Circle { c, r } => {
                    arc_points(*c, *r, 0.0, std::f64::consts::TAU, &mut pts);
                    pts.pop();
                    closed = true;
                    corners = Some(vec![]);
                    center = Some(*c);
                    shape = Shape::Circle;
                    radius = r.abs();
                    exact = Some(r.abs() * std::f64::consts::TAU);
                }
                Ent::Ellipse { c, major, ratio, t0, t1 } => {
                    shape = Shape::Curve;
                    let mut sweep = t1 - t0;
                    while sweep <= 0.0 {
                        sweep += std::f64::consts::TAU;
                    }
                    let n = ((sweep / (std::f64::consts::PI / 36.0)).ceil() as usize).clamp(4, 144);
                    let minor = [-major[1] * ratio, major[0] * ratio];
                    for i in 0..=n {
                        let t = t0 + sweep * i as f64 / n as f64;
                        let (s, co) = t.sin_cos();
                        pts.push([c[0] + major[0] * co + minor[0] * s, c[1] + major[1] * co + minor[1] * s]);
                    }
                    let full = sweep > std::f64::consts::TAU - 1e-6;
                    corners = Some(if full { vec![] } else { vec![0, n as u32] });
                    center = Some(*c);
                }
                Ent::Spline { degree, knots, ctrl, weights, fit, closed: cl } => {
                    shape = Shape::Curve;
                    pts = spline_points(*degree, knots, ctrl, weights, fit);
                    closed = *cl && pts.len() > 2 && {
                        let (a, b) = (pts[0], pts[pts.len() - 1]);
                        (a[0] - b[0]).abs() + (a[1] - b[1]).abs() > 1e-9
                    };
                    corners = Some(if *cl || pts.is_empty() { vec![] } else { vec![0, pts.len() as u32 - 1] });
                }
                Ent::Text { p, h, rot, s, ha, va } => {
                    let s = clean_text(s);
                    if s.is_empty() || !h.is_finite() || *h <= 0.0 {
                        continue;
                    }
                    let q = xf.apply(*p);
                    let (sn, cs) = rot.sin_cos();
                    let dir = [xf.a * cs + xf.c * sn, xf.b * cs + xf.d * sn];
                    let up = [-xf.a * sn + xf.c * cs, -xf.b * sn + xf.d * cs];
                    let rot = dir[1].atan2(dir[0]);
                    let h = h * (up[0] * up[0] + up[1] * up[1]).sqrt();
                    if !q[0].is_finite() || !q[1].is_finite() || !h.is_finite() {
                        continue;
                    }
                    self.out.texts.push(PText { p: q, h, rot, s, ha: *ha, va: *va, layer, color, ins });
                    self.budget = self.budget.saturating_sub(4);
                    continue;
                }
                Ent::Insert { block, p, sx, sy, rot, cols, rows, dx, dy } => {
                    if depth >= 12 {
                        continue;
                    }
                    let Some(b) = self.raw.blocks.get(block) else { continue };
                    if b.name.to_ascii_lowercase().starts_with("*paper_space") || b.ents.is_empty() {
                        continue;
                    }
                    let (sx, sy) = (if *sx == 0.0 { 1.0 } else { *sx }, if *sy == 0.0 { 1.0 } else { *sy });
                    for ci in 0..(*cols).clamp(1, 200) {
                        for ri in 0..(*rows).clamp(1, 200) {
                            let m = xf
                                .mul(&Xf::translate(p[0], p[1]))
                                .mul(&Xf::rotate(*rot))
                                .mul(&Xf::translate(ci as f64 * dx, ri as f64 * dy))
                                .mul(&Xf::scale(sx, sy))
                                .mul(&Xf::translate(-b.base[0], -b.base[1]));
                            let ents: &'a [RawEnt] = &self.raw.blocks[block].ents;
                            let at = xf.mul(&Xf::translate(p[0], p[1])).mul(&Xf::rotate(*rot)).apply([ci as f64 * dx, ri as f64 * dy]);
                            let id = self.out.inserts.len() as u32;
                            self.out.inserts.push(CadIns { name: b.name.clone(), layer, p: at, rot: m.b.atan2(m.a), parent: ins, lo: at, hi: at });
                            let (np, nt) = (self.out.prims.len(), self.out.texts.len());
                            self.emit(ents, m, Some((layer, color)), depth + 1, id);
                            let mut seen = false;
                            let (mut lo, mut hi) = ([f64::MAX; 2], [f64::MIN; 2]);
                            for q in self.out.prims[np..].iter().flat_map(|p| p.pts.iter()).chain(self.out.texts[nt..].iter().map(|t| &t.p)) {
                                lo = [lo[0].min(q[0]), lo[1].min(q[1])];
                                hi = [hi[0].max(q[0]), hi[1].max(q[1])];
                                seen = true;
                            }
                            if seen {
                                let e = &mut self.out.inserts[id as usize];
                                e.lo = lo;
                                e.hi = hi;
                            }
                        }
                    }
                    continue;
                }
            }
            if pts.len() < 2 || pts.iter().any(|p| !p[0].is_finite() || !p[1].is_finite()) {
                continue;
            }
            let pts: Vec<[f64; 2]> = pts.iter().map(|p| xf.apply(*p)).collect();
            self.budget = self.budget.saturating_sub(pts.len());
            let center = center.map(|c| xf.apply(c));
            let scale = xf.uniform();
            let len = match (exact, scale) {
                (Some(l), Some(s)) => l * s,
                _ => path_len(&pts, closed),
            };
            if re.aux {
                shape = Shape::Aux;
            } else if shape == Shape::Circle && scale.is_none() {
                shape = Shape::Curve;
            }
            let r = if shape == Shape::Circle { radius * scale.unwrap_or(1.0) } else { 0.0 };
            self.out.prims.push(Prim { pts, closed, layer, color, corners, center, shape, len, r, ins });
        }
    }
}

/// Expand blocks, tessellate curves and resolve colours.
pub fn flatten(raw: &RawDrawing) -> CadDrawing {
    let mut f = Flat {
        raw,
        out: CadDrawing { version: raw.version.clone(), insunits: raw.insunits, lunits: raw.lunits, metric: raw.metric, ..Default::default() },
        layer_ix: HashMap::new(),
        budget: 4_000_000,
    };
    f.emit(&raw.model, Xf::ID, None, 0, NO_INS);
    let mut out = f.out;
    // Extents. Drawings often hold a few stray objects far away from the plan; when the
    // full extents are many times larger than where nearly everything is, use the core.
    let mut xs: Vec<f64> = vec![];
    let mut ys: Vec<f64> = vec![];
    let (mut lo, mut hi) = ([f64::MAX; 2], [f64::MIN; 2]);
    let mut add = |q: [f64; 2], sample: bool, xs: &mut Vec<f64>, ys: &mut Vec<f64>| {
        lo = [lo[0].min(q[0]), lo[1].min(q[1])];
        hi = [hi[0].max(q[0]), hi[1].max(q[1])];
        if sample {
            xs.push(q[0]);
            ys.push(q[1]);
        }
    };
    for p in &out.prims {
        let step = (p.pts.len() / 8).max(1);
        for (k, q) in p.pts.iter().enumerate() {
            add(*q, k % step == 0, &mut xs, &mut ys);
        }
    }
    for t in &out.texts {
        add(t.p, true, &mut xs, &mut ys);
    }
    if !xs.is_empty() {
        // per axis: from the median outwards, stop at a gap far larger than the spread
        fn core(v: &mut [f64]) -> (f64, f64) {
            v.sort_by(|a, b| a.total_cmp(b));
            let n = v.len();
            let m = n / 2;
            let spread = (v[n * 9 / 10] - v[n / 10]).max((v[n - 1] - v[0]) * 1e-4).max(1e-9);
            let gap = spread * 8.0;
            let (mut a, mut b) = (m, m);
            while a > 0 && v[a] - v[a - 1] <= gap {
                a -= 1;
            }
            while b + 1 < n && v[b + 1] - v[b] <= gap {
                b += 1;
            }
            (v[a], v[b])
        }
        let (x0, x1) = core(&mut xs);
        let (y0, y1) = core(&mut ys);
        let inside = |q: &[f64; 2]| q[0] >= x0 && q[0] <= x1 && q[1] >= y0 && q[1] <= y1;
        let (mut clo, mut chi) = ([f64::MAX; 2], [f64::MIN; 2]);
        for q in out.prims.iter().flat_map(|p| p.pts.iter()).chain(out.texts.iter().map(|t| &t.p)) {
            if inside(q) {
                clo = [clo[0].min(q[0]), clo[1].min(q[1])];
                chi = [chi[0].max(q[0]), chi[1].max(q[1])];
            }
        }
        if clo[0] <= chi[0] {
            out.lo = clo;
            out.hi = chi;
        } else {
            out.lo = lo;
            out.hi = hi;
        }
    }
    out.find_unit();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn samples() -> Option<std::path::PathBuf> {
        std::env::var_os("PLANBOM_SAMPLES").map(std::path::PathBuf::from)
    }

    /// Draw a flattened drawing into a PNG (for eyeballing reader output).
    fn render(d: &CadDrawing, path: &std::path::Path) {
        // PLANBOM_VIEW = "x0,y0,x1,y1": only that part, as fractions of the drawing, larger
        let part: Vec<f64> = std::env::var("PLANBOM_VIEW").map(|s| s.split(',').filter_map(|v| v.parse().ok()).collect()).unwrap_or_default();
        let (w, h) = if part.len() == 4 { (1500usize, 1000usize) } else { (900, 640) };
        let mut img = vec![255u8; w * h * 3];
        let (mut lo, mut hi) = (d.lo, d.hi);
        if let [x0, y0, x1, y1] = part[..] {
            let z = d.size();
            (lo, hi) = ([d.lo[0] + z[0] * x0, d.lo[1] + z[1] * y0], [d.lo[0] + z[0] * x1, d.lo[1] + z[1] * y1]);
        }
        let s = ((w - 20) as f64 / (hi[0] - lo[0]).max(1e-9)).min((h - 20) as f64 / (hi[1] - lo[1]).max(1e-9));
        let tx = |p: [f64; 2]| -> (f64, f64) { (10.0 + (p[0] - lo[0]) * s, h as f64 - 10.0 - (p[1] - lo[1]) * s) };
        let mut plot = |x: f64, y: f64, c: [u8; 3]| {
            if x >= 0.0 && y >= 0.0 && (x as usize) < w && (y as usize) < h {
                let i = (y as usize * w + x as usize) * 3;
                img[i..i + 3].copy_from_slice(&c);
            }
        };
        for p in &d.prims {
            let n = p.pts.len();
            let segs = if p.closed { n } else { n - 1 };
            let c = if p.color == [255, 255, 255] { [0, 0, 0] } else { p.color };
            for i in 0..segs {
                let (x0, y0) = tx(p.pts[i]);
                let (x1, y1) = tx(p.pts[(i + 1) % n]);
                let steps = ((x1 - x0).abs().max((y1 - y0).abs()) as usize).clamp(1, 4000);
                for k in 0..=steps {
                    let t = k as f64 / steps as f64;
                    plot(x0 + (x1 - x0) * t, y0 + (y1 - y0) * t, c);
                }
            }
        }
        for t in &d.texts {
            let (x, y) = tx(t.p);
            for k in 0..4 {
                plot(x + k as f64, y, [200, 0, 0]);
                plot(x, y - k as f64, [200, 0, 0]);
            }
        }
        let f = std::fs::File::create(path).unwrap();
        let mut enc = png::Encoder::new(std::io::BufWriter::new(f), w as u32, h as u32);
        enc.set_color(png::ColorType::Rgb);
        enc.set_depth(png::BitDepth::Eight);
        enc.write_header().unwrap().write_image_data(&img).unwrap();
    }

    #[test]
    fn layer_names_tell_what_they_are_for() {
        use LayerRole::*;
        for (n, r) in [
            ("A-WALL", Wall),
            ("벽체", Wall),
            ("0-WALL-CON", Wall),
            ("A-WALL-PATT", Note),
            ("A-DOOR", Door),
            ("창호", Window),
            ("A-GLAZ", Window),
            ("S-COLS", Column),
            ("M-DUCT-SUPP", Duct),
            ("급기덕트", Duct),
            ("M-DIFF", Terminal),
            ("F-SPRN-HEAD", Sprinkler),
            ("소화배관", Pipe),
            ("E-LITE", Light),
            ("케이블트레이", Tray),
            ("A-ANNO-DIMS", Note),
            ("0", Other),
            ("Layer1", Other),
        ] {
            assert_eq!(layer_role(n), r, "{n}");
        }
    }

    #[test]
    fn read_samples() {
        let Some(dir) = samples() else {
            eprintln!("PLANBOM_SAMPLES not set; skipping");
            return;
        };
        let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("shots").join("cad");
        let _ = std::fs::create_dir_all(&out);
        let mut names: Vec<_> = std::fs::read_dir(&dir).unwrap().filter_map(|e| e.ok()).map(|e| e.path()).collect();
        names.sort();
        for p in names {
            let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
            if ext != "dwg" && ext != "dxf" {
                continue;
            }
            let name = p.file_name().unwrap().to_string_lossy().to_string();
            if let Ok(only) = std::env::var("PLANBOM_ONLY") {
                if !name.contains(&only) {
                    continue;
                }
            }
            let t0 = std::time::Instant::now();
            let data = std::fs::read(&p).unwrap();
            if let Ok(raw) = parse(&data) {
                eprintln!("{:<22} raw: model {} blocks {} layers {} | {}", name, raw.model.len(), raw.blocks.len(), raw.layers.len(), raw.info);
            }
            match load(&p) {
                Ok(d) => {
                    let u = d.unit.mm / 1000.0;
                    let mut hs: Vec<f64> = d.texts.iter().map(|t| t.h).collect();
                    hs.sort_by(|a, b| a.total_cmp(b));
                    eprintln!(
                        "{:<22} {:<9} layers {:>3} prims {:>6} segs {:>7} texts {:>5} ins {:>4} size {:.1} x {:.1} letters {:.2} file {:?}/{:?}/{:?} -> {:?} {:?} = {:.2} x {:.2} m {:?}",
                        name,
                        d.version,
                        d.layers.len(),
                        d.prims.len(),
                        d.segment_count(),
                        d.texts.len(),
                        d.inserts.len(),
                        d.size()[0],
                        d.size()[1],
                        hs.get(hs.len() / 2).copied().unwrap_or(0.0),
                        d.insunits,
                        d.lunits,
                        d.metric,
                        d.unit,
                        d.paper,
                        d.size()[0] * u,
                        d.size()[1] * u,
                        t0.elapsed()
                    );
                    if std::env::var_os("PLANBOM_COUNT").is_some() {
                        let mut by: HashMap<&str, usize> = HashMap::new();
                        for i in &d.inserts {
                            *by.entry(&i.name).or_default() += 1;
                        }
                        let mut by: Vec<_> = by.into_iter().collect();
                        by.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
                        eprintln!("   blocks {:?}", &by[..by.len().min(40)]);
                    }
                    if std::env::var_os("PLANBOM_DEBUG").is_some() {
                        let mut v: Vec<&Prim> = d.prims.iter().collect();
                        let span = |p: &Prim| p.pts.iter().map(|q| q[0].abs().max(q[1].abs())).fold(0.0, f64::max);
                        v.sort_by(|a, b| span(b).total_cmp(&span(a)));
                        for p in v.iter().take(4) {
                            let (mut lo, mut hi) = ([f64::MAX; 2], [f64::MIN; 2]);
                            for q in &p.pts {
                                lo = [lo[0].min(q[0]), lo[1].min(q[1])];
                                hi = [hi[0].max(q[0]), hi[1].max(q[1])];
                            }
                            eprintln!("   prim pts {} layer {} closed {} bbox {:?}-{:?}", p.pts.len(), d.layers[p.layer as usize].name, p.closed, lo, hi);
                        }
                    }
                    render(&d, &out.join(format!("{}.png", name.replace('.', "_"))));
                }
                Err(e) => eprintln!("{:<22} ERROR {}", name, e.text(false)),
            }
        }
    }
}
