//! Autodesk Navisworks models (.nwd, .nwc): the model tree with its properties and the
//! placed 3D geometry, read straight from the file (Navisworks itself is not needed).
//!
//! The layout of these files is not published. What is known here follows the format notes
//! and the reader of NwcIO (https://github.com/IOExtend/NwcIO), used under this licence:
//!
//! MIT License. Copyright (c) 2026 mahach666
//!
//! Permission is hereby granted, free of charge, to any person obtaining a copy of this
//! software and associated documentation files (the "Software"), to deal in the Software
//! without restriction, including without limitation the rights to use, copy, modify, merge,
//! publish, distribute, sublicense, and/or sell copies of the Software, and to permit persons
//! to whom the Software is furnished to do so, subject to the following conditions:
//! The above copyright notice and this permission notice shall be included in all copies or
//! substantial portions of the Software.
//! THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED,
//! INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR
//! PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE
//! FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR
//! OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER
//! DEALINGS IN THE SOFTWARE.

#[cfg(test)]
mod check;
mod container;
mod frags;
mod geom;
mod object;
mod tree;
pub mod write;

pub use geom::{Geos, Rec, RecKind};

use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};
use std::sync::Arc;

/// "No such index" in the u32 tables.
pub const NONE: u32 = u32::MAX;

/// Why a file can't be shown.
#[derive(Clone, Debug, PartialEq)]
pub enum NwErr {
    /// Not a Navisworks file at all
    NotNw,
    /// A .nwf set: it only names other files
    Set,
    /// Written by a Navisworks release that is too old
    Old(i32),
    /// Nothing to show inside
    Empty,
    /// Damaged, protected, or something unknown
    Broken(String),
}

impl NwErr {
    pub fn text(&self, ko: bool) -> String {
        match (self, ko) {
            (NwErr::NotNw, true) => "Navisworks 파일(.nwd, .nwc)이 아닙니다.".into(),
            (NwErr::NotNw, false) => "This is not a Navisworks file (.nwd, .nwc).".into(),
            (NwErr::Set, true) => "이 파일은 다른 모델 파일의 목록만 들어 있는 NWF입니다. Navisworks에서 '게시' 또는 '다른 이름으로 저장'으로 NWD를 만들어 가져오세요.".into(),
            (NwErr::Set, false) => "This is an NWF: it only lists other model files. In Navisworks use Publish or Save As to make an NWD, and import that.".into(),
            (NwErr::Old(v), true) => format!("너무 오래된 Navisworks 형식입니다 (형식 {v}). 새 버전에서 NWD로 다시 저장해 주세요."),
            (NwErr::Old(v), false) => format!("This Navisworks format is too old (format {v}). Please save it as an NWD again with a newer release."),
            (NwErr::Empty, true) => "파일 안에 표시할 3D 형상이 없습니다.".into(),
            (NwErr::Empty, false) => "There is no 3D geometry to show in this file.".into(),
            (NwErr::Broken(why), true) => format!("파일을 읽을 수 없습니다. 암호로 보호되었거나 손상된 파일일 수 있습니다. ({why})"),
            (NwErr::Broken(why), false) => format!("The file can't be read. It may be protected with a password or damaged. ({why})"),
        }
    }
}

/// A property value. The kinds are the ones Navisworks itself has.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PV {
    None,
    Num(f64),
    /// In the units of the file (feet for a Revit model)
    Len(f64),
    /// Radians
    Angle(f64),
    /// In the file's units squared
    Area(f64),
    /// In the file's units cubed
    Vol(f64),
    Int(i64),
    Bool(bool),
    /// Seconds since 1970
    Time(i64),
    /// A text in the book
    Str(u32),
}

#[derive(Clone, Copy, Debug)]
pub struct Prop {
    pub key: u32,
    pub v: PV,
}

/// One group of properties, shown in Navisworks as a tab.
#[derive(Clone, Copy, Debug)]
pub struct Tab {
    /// Texts in the book: what is shown, and the name inside the file
    pub name: u32,
    pub internal: u32,
    pub first: u32,
    pub len: u32,
}

/// Fast hashing for the many short texts (FxHash).
#[derive(Default)]
pub struct Fx(u64);

impl Hasher for Fx {
    fn write(&mut self, b: &[u8]) {
        for c in b.chunks(8) {
            let mut w = [0u8; 8];
            w[..c.len()].copy_from_slice(c);
            self.write_u64(u64::from_le_bytes(w) ^ ((c.len() as u64) << 56));
        }
    }
    fn write_u32(&mut self, v: u32) {
        self.write_u64(v as u64);
    }
    fn write_u64(&mut self, v: u64) {
        self.0 = (self.0.rotate_left(5) ^ v).wrapping_mul(0x51_7c_c1_b7_27_22_0a_95);
    }
    fn write_u8(&mut self, v: u8) {
        self.write_u64(v as u64);
    }
    fn write_usize(&mut self, v: usize) {
        self.write_u64(v as u64);
    }
    fn finish(&self) -> u64 {
        self.0 ^ (self.0 >> 29)
    }
}

pub type FxMap<K, V> = HashMap<K, V, BuildHasherDefault<Fx>>;

/// All texts, property names and property tabs of a file, each stored once.
#[derive(Default)]
pub struct Book {
    strs: Vec<Arc<str>>,
    str_ids: FxMap<Arc<str>, u32>,
    /// (shown name, name inside the file)
    keys: Vec<(u32, u32)>,
    key_ids: FxMap<(u32, u32), u32>,
    pub tabs: Vec<Tab>,
    pub props: Vec<Prop>,
}

impl Book {
    pub fn new() -> Book {
        let mut b = Book::default();
        b.put("");
        b
    }
    pub fn put(&mut self, s: &str) -> u32 {
        if let Some(i) = self.str_ids.get(s) {
            return *i;
        }
        let i = self.strs.len() as u32;
        let a: Arc<str> = s.into();
        self.strs.push(a.clone());
        self.str_ids.insert(a, i);
        i
    }
    pub fn s(&self, i: u32) -> &str {
        self.strs.get(i as usize).map(|s| &**s).unwrap_or("")
    }
    /// The id of a text, when the file has it.
    pub fn find(&self, s: &str) -> Option<u32> {
        self.str_ids.get(s).copied()
    }
    pub fn key(&mut self, shown: u32, internal: u32) -> u32 {
        if let Some(i) = self.key_ids.get(&(shown, internal)) {
            return *i;
        }
        let i = self.keys.len() as u32;
        self.keys.push((shown, internal));
        self.key_ids.insert((shown, internal), i);
        i
    }
    pub fn shown(&self, key: u32) -> &str {
        self.keys.get(key as usize).map(|k| self.s(k.0)).unwrap_or("")
    }
    pub fn internal(&self, key: u32) -> &str {
        self.keys.get(key as usize).map(|k| self.s(k.1)).unwrap_or("")
    }
    pub fn key_pair(&self, key: u32) -> (u32, u32) {
        self.keys.get(key as usize).copied().unwrap_or((0, 0))
    }
    pub fn key_count(&self) -> usize {
        self.keys.len()
    }
    pub fn tab_props(&self, tab: u32) -> &[Prop] {
        let Some(t) = self.tabs.get(tab as usize) else { return &[] };
        self.props.get(t.first as usize..(t.first + t.len) as usize).unwrap_or(&[])
    }
    pub(crate) fn one_prop(&mut self, name: u32, internal: u32, key: u32, v: PV) -> u32 {
        let first = self.props.len() as u32;
        self.props.push(Prop { key, v });
        self.tabs.push(Tab { name, internal, first, len: 1 });
        self.tabs.len() as u32 - 1
    }
}

/// One line of the model tree. The tree is stored in reading order: the things inside
/// node `i` are `i + 1 .. end`.
#[derive(Clone, Copy, Debug)]
pub struct Node {
    /// Text in the book
    pub name: u32,
    /// Kind of object (a key in the book)
    pub kind: u32,
    /// Material name (text in the book), or NONE
    pub mat: u32,
    pub parent: u32,
    pub end: u32,
    /// Its tabs are `tab_refs[tabs..tabs + tab_n]`
    pub tabs: u32,
    pub tab_n: u32,
    pub depth: u16,
    /// 32 file, 53 group, 22 leaf
    pub tag: u8,
    /// 1 hidden in the file; the other bits tell what a node stands for
    pub flags: i32,
    /// The number of the element this node stands for, 0 for none
    pub elem: u32,
}

impl Node {
    pub fn hidden(&self) -> bool {
        self.flags & 1 != 0
    }
}

/// A placement: columns of the 3×3 part and the shift, in file units.
#[derive(Clone, Copy, Debug)]
pub struct Pose {
    pub m: [[f32; 3]; 3],
    pub t: [f64; 3],
    /// Mirrored: the triangles turn the other way
    pub flip: bool,
}

impl Pose {
    pub fn apply(&self, v: [f32; 3]) -> [f64; 3] {
        let mut o = self.t;
        for (k, c) in self.m.iter().enumerate() {
            for a in 0..3 {
                o[a] += c[a] as f64 * v[k] as f64;
            }
        }
        o
    }
}

/// One piece of geometry placed in the model.
#[derive(Clone, Copy, Debug)]
pub struct Frag {
    pub node: u32,
    pub rec: u32,
    pub pose: u32,
    pub rgba: [u8; 4],
}

/// Where a part of the model comes from.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Source {
    pub node: u32,
    pub loader: String,
    pub path: String,
    /// The unit code of the file, -1 when unknown
    pub unit: i32,
}

/// Something that could not be read completely.
#[derive(Clone, Debug, PartialEq)]
pub enum Warn {
    /// The tree stops early (technical reason)
    Tree(String),
    /// Placements stop early
    Frags(String),
    /// So many geometry records are of an unknown kind
    Records(usize),
    /// So many point clouds are left out
    Clouds(usize),
    /// So many texts are left out
    Texts(usize),
    /// The files in it were made in different units
    Units,
}

pub struct NwModel {
    pub version: i32,
    pub loader: String,
    /// The file the model was made from (as written in the file)
    pub source: String,
    /// Millimetres in one file unit; None when the file does not say
    pub unit_mm: Option<f64>,
    pub book: Book,
    pub nodes: Vec<Node>,
    pub tab_refs: Vec<u32>,
    pub geos: Geos,
    pub poses: Vec<Pose>,
    pub frags: Vec<Frag>,
    /// Box of everything, in file units
    pub lo: [f64; 3],
    pub hi: [f64; 3],
    pub sources: Vec<Source>,
    pub warns: Vec<Warn>,
}

/// Millimetres in the unit with this code.
pub fn unit_of_code(code: i32) -> Option<f64> {
    Some(match code {
        0 => 1000.0,
        1 => 10.0,
        2 => 1.0,
        3 => 304.8,
        4 => 25.4,
        5 => 914.4,
        6 => 1_000_000.0,
        7 => 1_609_344.0,
        8 => 0.001,
        9 => 0.0254,
        10 => 0.000_025_4,
        _ => return None,
    })
}

impl NwModel {
    pub fn name(&self, node: u32) -> &str {
        self.nodes.get(node as usize).map(|n| self.book.s(n.name)).unwrap_or("")
    }
    pub fn node_tabs(&self, node: u32) -> &[u32] {
        let Some(n) = self.nodes.get(node as usize) else { return &[] };
        self.tab_refs.get(n.tabs as usize..(n.tabs + n.tab_n) as usize).unwrap_or(&[])
    }
    /// The nodes directly inside node `i`.
    pub fn children(&self, i: u32) -> impl Iterator<Item = u32> + '_ {
        let end = self.nodes.get(i as usize).map(|n| n.end).unwrap_or(0);
        let mut at = i + 1;
        std::iter::from_fn(move || {
            if at >= end {
                return None;
            }
            let c = at;
            at = self.nodes.get(at as usize)?.end.max(at + 1);
            Some(c)
        })
    }
    pub fn triangle_count(&self) -> usize {
        self.frags.iter().map(|f| self.geos.recs[f.rec as usize].tri_count()).sum()
    }
    pub fn line_count(&self) -> usize {
        self.frags.iter().map(|f| self.geos.recs[f.rec as usize].seg_count()).sum()
    }
}

/// Is this the start of a Navisworks file?
pub fn is_navisworks(d: &[u8]) -> bool {
    d.starts_with(container::MARK)
}

/// Read a .nwd or .nwc file.
pub fn load(d: &[u8]) -> Result<NwModel, NwErr> {
    let c = container::open(d)?;
    let mut warns = vec![];
    let mut book = Book::new();

    // the tree
    let shared = c.entry(&["LcOpNwdSharedNodes", "LcOpSharedNodes"]).and_then(|e| c.single(e)).and_then(|s| container::le32(&s, 0)).unwrap_or(0).max(0) as usize;
    let mut nodes = vec![];
    let mut tab_refs = vec![];
    let mut sources = vec![];
    if let Some(data) = c.entry(&["LcOpNwdLogicalHierarchy"]).and_then(|e| c.single(e)) {
        let roots = c.entry(&["LcOaPartitionProps"]).map(|e| c.streams(e)).unwrap_or_default();
        let mut t = tree::read(&mut book, &data, &roots, shared);
        if let Some(e) = t.err.take() {
            warns.push(Warn::Tree(e));
        }
        (nodes, sources) = t.expand();
        tab_refs = t.tab_refs;
    }
    if nodes.is_empty() {
        nodes.push(Node { name: 0, kind: NONE, mat: NONE, parent: NONE, end: 1, tabs: 0, tab_n: 0, depth: 0, tag: 0, flags: 0, elem: 0 });
    }

    // geometry and where it stands
    let (mut geos, clouds, texts, bad) = match c.entry(&["LcOpNwdGeometry"]) {
        Some(e) => geom::read(&c, e).map_err(NwErr::Broken)?,
        None => (Geos::default(), 0, 0, 0),
    };
    let mut placed = frags::Placed::default();
    if let Some(data) = c.entry(&["LcOpNwdFragments"]).and_then(|e| c.single(e)) {
        placed = frags::read(&data, shared, c.version);
        if let Some(e) = placed.err.take() {
            warns.push(Warn::Frags(e));
        }
    }
    if geos.recs.is_empty() || placed.frags.is_empty() {
        return Err(NwErr::Empty);
    }
    if bad > 0 {
        warns.push(Warn::Records(bad));
    }
    if clouds > 0 {
        warns.push(Warn::Clouds(clouds));
    }
    if texts > 0 {
        warns.push(Warn::Texts(texts));
    }
    // pieces whose place in the tree was not read go into a node of their own
    let known = nodes.len() as u32;
    let recs = geos.recs.len() as u32;
    let mut lost = false;
    placed.frags.retain_mut(|f| {
        if f.node >= known {
            f.node = known;
            lost = true;
        }
        f.rec < recs
    });
    if lost {
        nodes[0].end = known + 1;
        nodes.push(Node { name: 0, kind: NONE, mat: NONE, parent: 0, end: known + 1, tabs: 0, tab_n: 0, depth: 1, tag: 22, flags: 0, elem: 0 });
    }

    let mut m = NwModel {
        version: c.version,
        loader: String::new(),
        source: String::new(),
        unit_mm: None,
        book,
        nodes,
        tab_refs,
        geos: std::mem::take(&mut geos),
        poses: placed.poses,
        frags: placed.frags,
        lo: [0.0; 3],
        hi: [0.0; 3],
        sources,
        warns,
    };
    let (lo, hi) = m.bounds();
    m.lo = lo;
    m.hi = hi;
    where_from(&c, &mut m);
    Ok(m)
}

impl NwModel {
    /// Box of a placed piece in file units.
    pub fn frag_box(&self, f: &Frag) -> ([f64; 3], [f64; 3]) {
        let r = &self.geos.recs[f.rec as usize];
        let p = &self.poses[f.pose as usize];
        let mut lo = [f64::MAX; 3];
        let mut hi = [f64::MIN; 3];
        for k in 0..8 {
            let c = [if k & 1 == 0 { r.lo[0] } else { r.hi[0] }, if k & 2 == 0 { r.lo[1] } else { r.hi[1] }, if k & 4 == 0 { r.lo[2] } else { r.hi[2] }];
            let w = p.apply(c);
            for a in 0..3 {
                lo[a] = lo[a].min(w[a]);
                hi[a] = hi[a].max(w[a]);
            }
        }
        (lo, hi)
    }

    fn bounds(&self) -> ([f64; 3], [f64; 3]) {
        let mut lo = [f64::MAX; 3];
        let mut hi = [f64::MIN; 3];
        for f in &self.frags {
            if self.geos.recs[f.rec as usize].vn == 0 {
                continue;
            }
            let (a, b) = self.frag_box(f);
            for k in 0..3 {
                lo[k] = lo[k].min(a[k]);
                hi[k] = hi[k].max(b[k]);
            }
        }
        if lo[0] > hi[0] {
            return ([0.0; 3], [0.0; 3]);
        }
        (lo, hi)
    }
}

/// The program and file a model comes from, and its unit.
fn where_from(c: &container::Container, m: &mut NwModel) {
    let part = c.entry(&["LcOpNwdPartition"]).and_then(|e| c.single(e)).and_then(|d| tree::partition_source(&d));
    let head = c.dir.iter().find(|e| e.name == "LcOpDBCache").and_then(|e| c.single(e)).and_then(|d| tree::cache_source(&d));
    if let Some(s) = &part {
        m.loader = s.loader.clone();
        m.source = s.path.clone();
        m.unit_mm = unit_of_code(s.unit);
    }
    if let Some((path, loader)) = head {
        if m.loader.is_empty() {
            m.loader = loader;
        }
        if m.source.is_empty() {
            m.source = path;
        }
    }
    if m.sources.len() == 1 {
        let s = &m.sources[0];
        if m.loader.is_empty() {
            m.loader = s.loader.clone();
        }
        if m.source.is_empty() {
            m.source = s.path.clone();
        }
    }
    // models that come out of Revit are always in feet
    if m.unit_mm.is_none() && (m.loader.contains("lcldrevit") || m.loader == "nwexportrevit") {
        m.unit_mm = Some(304.8);
    }
    // put together from several files: their unit, when all of them name the same one
    let mut units = m.sources.iter().filter_map(|s| unit_of_code(s.unit));
    if let Some(u) = units.next() {
        if !units.all(|v| v == u) {
            m.warns.push(Warn::Units);
        } else if m.unit_mm.is_none() {
            m.unit_mm = Some(u);
        }
    }
}
