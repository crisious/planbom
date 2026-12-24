//! Writing the same layout, as far as the reader knows it. The example model of the library is
//! made with this, and the tests read back what it wrote. It is no export for Navisworks:
//! parts that Navisworks itself looks for are missing.

use flate2::{write::ZlibEncoder, Compression};
use std::collections::HashMap;
use std::io::Write;

/// A value of a property.
#[derive(Clone, Debug, PartialEq)]
pub enum Val {
    Text(String),
    /// Lengths, areas and volumes are in the units of the file
    Len(f64),
    Area(f64),
    Vol(f64),
    Int(i32),
}

/// A group of properties.
#[derive(Clone, Debug)]
pub struct Tab {
    pub name: String,
    pub internal: &'static str,
    /// (shown, name in the file, value)
    pub props: Vec<(String, &'static str, Val)>,
    /// Tabs with the same number here are stored once for all their nodes
    pub share: Option<u32>,
}

/// Something that can be drawn, stored once and placed as often as needed.
#[derive(Clone, Debug)]
pub enum Shape {
    /// Corners, and the faces between them, counter-clockwise seen from outside
    Solid(Vec<[f32; 3]>, Vec<Vec<usize>>),
    /// The side of a cylinder from `a` to `b`
    Side { a: [f32; 3], b: [f32; 3], r: f32 },
    /// A disc that looks towards `up`
    Disc { c: [f32; 3], up: [f32; 3], r: f32 },
    Lines(Vec<Vec<[f32; 3]>>, [u8; 4]),
}

/// How a shape is placed. The format has these ways.
#[derive(Clone, Copy, Debug)]
#[allow(dead_code)] // the example needs only some of them, the tests all
pub enum At {
    /// No placement of its own: the shape brings its place along
    Free([f64; 3]),
    Move([f64; 3]),
    /// Turned by a quaternion (x, y, z, w)
    Turn([f64; 3], [f64; 4]),
    /// Turned and made larger
    Size([f64; 3], [f64; 4], f64),
    /// Images of the three axes
    Any([[f32; 3]; 3], [f64; 3]),
}

#[derive(Clone, Debug)]
pub struct Put {
    /// Number of the shape
    pub shape: usize,
    pub at: At,
    pub rgba: [u8; 4],
}

/// Where a file inside the model comes from.
#[derive(Clone, Debug, Default)]
pub struct From {
    pub path: String,
    pub loader: String,
    /// See `unit_of_code`
    pub unit: i32,
    pub lights: usize,
    /// The shorter way to end it
    pub short: bool,
}

/// A line of the model tree. Only leaves have shapes.
#[derive(Clone, Debug, Default)]
pub struct Nd {
    pub name: String,
    /// (shown, name in the file)
    pub kind: (String, String),
    pub flags: i32,
    pub elem: i32,
    pub tabs: Vec<Tab>,
    pub mat: Option<String>,
    pub kids: Vec<Nd>,
    pub puts: Vec<Put>,
    /// Is a file inside the model
    pub from: Option<From>,
    /// Can have others inside, even if there are none
    pub group: bool,
}

pub struct Nwd {
    pub top: Vec<Nd>,
    pub shapes: Vec<Shape>,
    pub from: From,
    pub version: i32,
    /// Bits of a surface direction: 8 or 16
    pub bits: u32,
    /// Plain lists instead of packed ones
    pub plain: bool,
}

const HEAD: &str = "#LcUStream-V1.1 binary double release C lichunk-008\n";

/// Numbers and texts the way a piece holds them.
#[derive(Default)]
struct Buf {
    d: Vec<u8>,
    objects: i32,
    keys: HashMap<(String, String), i32>,
}

impl Buf {
    fn i(&mut self, v: i32) {
        self.d.extend(v.to_le_bytes());
    }
    fn e(&mut self, v: &[f32]) {
        for x in v {
            self.d.extend(x.to_le_bytes());
        }
    }
    fn pad(&mut self, to: usize) {
        while self.d.len() % to != 0 {
            self.d.push(0);
        }
    }
    fn f(&mut self, v: &[f64]) {
        self.pad(8);
        for x in v {
            self.d.extend(x.to_le_bytes());
        }
    }
    fn s(&mut self, s: &str) {
        self.i(s.len() as i32);
        self.d.extend(s.as_bytes());
        self.pad(4);
    }
    /// The start of an object: its number and class.
    fn new(&mut self, class: i32) -> i32 {
        let id = 100 + self.objects;
        self.objects += 1;
        self.i(id);
        self.i(class);
        id
    }
    fn old(&mut self, id: i32) {
        self.i(1);
        self.i(id);
    }
    fn key(&mut self, shown: &str, internal: &str) {
        let k = (shown.to_string(), internal.to_string());
        if let Some(id) = self.keys.get(&k) {
            return self.old(*id);
        }
        let id = self.new(52);
        self.s(shown);
        self.s(internal);
        self.keys.insert(k, id);
    }
    fn tab(&mut self, t: &Tab) {
        self.s(&t.name);
        self.key(&t.name, t.internal);
        self.i(0);
        self.i(t.props.len() as i32);
        for (shown, internal, v) in &t.props {
            self.key(shown, internal);
            match v {
                Val::Text(s) => {
                    self.i(4);
                    self.s(s);
                }
                Val::Len(v) => {
                    self.i(6);
                    self.f(&[*v]);
                }
                Val::Area(v) => {
                    self.i(10);
                    self.f(&[*v]);
                }
                Val::Vol(v) => {
                    self.i(11);
                    self.f(&[*v]);
                }
                Val::Int(v) => {
                    self.i(2);
                    self.i(*v);
                }
            }
        }
    }
    /// What stands behind the nodes of a file.
    fn trailer(&mut self, f: &From) {
        self.i(2);
        self.i(f.lights as i32);
        for k in 0..f.lights {
            self.new(27);
            self.i(1);
            self.i(k as i32 % 2);
            self.f(&[0.5; 13]);
        }
        self.f(&[0.0; 3]);
        self.i(0);
        self.s(&f.loader);
        self.i(1);
        self.i(f.unit);
        self.i(0);
        self.f(&[0.0; 6]);
        self.i(0);
        self.i(-1); // no text
        self.i(0);
        self.s(&f.path);
        self.f(&[0.0; 7]);
        self.i(0);
        if !f.short {
            self.i(2);
        }
    }

    /// Numbers of `w` bits, the highest bit first, in whole words.
    fn packed(&mut self, v: impl IntoIterator<Item = u32>, w: u32) {
        let (mut acc, mut have) = (0u64, 0);
        for x in v {
            acc = (acc << w) | (x as u64 & ((1u64 << w) - 1));
            have += w;
            while have >= 32 {
                have -= 32;
                self.d.extend(((acc >> have) as u32).to_le_bytes());
                acc &= (1u64 << have) - 1;
            }
        }
        if have > 0 {
            self.d.extend(((acc << (32 - have)) as u32).to_le_bytes());
        }
    }

    /// A list of numbers as runs and repeats; -1 to -6 are the six main directions.
    fn tokens(&mut self, v: &[i32]) {
        let (mut i, mut next) = (0, 0);
        while i < v.len() {
            let x = v[i];
            let same = |k: usize| v.get(i + k) == Some(&x);
            if x == next {
                let mut n = 1;
                while n < 64 && v.get(i + n) == Some(&(next + n as i32)) {
                    n += 1;
                }
                self.d.push(n as u8 - 1);
                next += n as i32;
                i += n;
            } else if i > 0 && v[i - 1] == x {
                let n = (1..64).take_while(|k| same(*k)).count() + 1;
                self.d.push(0x7F + n as u8);
                i += n;
            } else {
                match (1..=i.min(4095)).find(|d| v[i - d] == x) {
                    Some(d) if d < 64 => self.d.push(0x40 + d as u8),
                    Some(d) => self.d.extend([0xE0 | (d >> 8) as u8, d as u8]),
                    None if x < 0 => self.d.push((0xCF - x) as u8),
                    None => self.d.extend([0xF0, (x >> 8) as u8, x as u8]),
                }
                i += 1;
            }
        }
        self.pad(4);
    }
}

fn zip(d: &[u8]) -> Vec<u8> {
    let mut z = ZlibEncoder::new(vec![], Compression::best());
    // writing into memory can't fail
    let _ = z.write_all(d);
    z.finish().unwrap_or_default()
}

/// Reads the corners of a polygon as a strip of triangles: 0, 1, last, 2, last but one, …
fn strip(f: &[usize]) -> Vec<usize> {
    let mut out = vec![f[0]];
    let (mut a, mut b) = (1, f.len() - 1);
    while a <= b {
        out.push(f[a]);
        if a < b {
            out.push(f[b]);
        }
        a += 1;
        b -= 1;
    }
    out
}

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn cross(u: [f32; 3], v: [f32; 3]) -> [f32; 3] {
    [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]]
}

fn unit(v: [f32; 3]) -> [f32; 3] {
    let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt().max(1e-12);
    v.map(|x| x / l)
}

/// Two directions across this one.
fn across(d: [f32; 3]) -> ([f32; 3], [f32; 3]) {
    let u = unit(cross(d, if d[2].abs() < 0.9 { [0.0, 0.0, 1.0] } else { [1.0, 0.0, 0.0] }));
    (u, unit(cross(d, u)))
}

/// A record, how many triangles or lines it has, and its box.
fn record(s: &Shape, how: &Nwd) -> (Vec<u8>, i32, [f32; 6]) {
    let mut b = Buf::default();
    b.i(100);
    let mut lo = [f32::MAX; 3];
    let mut hi = [f32::MIN; 3];
    let mut grow = |p: [f32; 3]| {
        for k in 0..3 {
            lo[k] = lo[k].min(p[k]);
            hi[k] = hi[k].max(p[k]);
        }
    };
    let count;
    match s {
        Shape::Solid(pts, faces) => {
            b.i(94);
            let strips: Vec<Vec<usize>> = faces.iter().map(|f| strip(f)).collect();
            let corners: Vec<usize> = strips.iter().flatten().copied().collect();
            let n = corners.len() as i32;
            count = strips.iter().map(|s| s.len() as i32 - 2).sum();
            corners.iter().for_each(|c| grow(pts[*c]));
            // every corner looks the way its face does
            let looks: Vec<[f32; 3]> = faces.iter().zip(&strips).flat_map(|(f, s)| vec![unit(cross(sub(pts[f[1]], pts[f[0]]), sub(pts[f[2]], pts[f[0]]))); s.len()]).collect();
            b.i(101);
            b.i(60);
            b.i(n);
            if how.plain {
                corners.iter().for_each(|c| b.e(&pts[*c]));
                b.i(0);
                b.i(102);
                b.i(100);
                b.i(n);
                for v in looks.iter().flatten() {
                    b.d.extend(((v * 32767.0).round() as i16).to_le_bytes());
                }
                b.pad(4);
                b.i(0);
                b.i(strips.len() as i32);
                strips.iter().for_each(|s| b.d.extend((s.len() as u16).to_le_bytes()));
                b.pad(4);
                b.i(0);
            } else {
                // each place once, in the order it is needed
                let mut number: HashMap<usize, i32> = HashMap::new();
                let mut places = vec![];
                let map: Vec<i32> = corners
                    .iter()
                    .map(|c| {
                        *number.entry(*c).or_insert_with(|| {
                            places.push(pts[*c]);
                            places.len() as i32 - 1
                        })
                    })
                    .collect();
                b.i(places.len() as i32 * 3);
                places.iter().for_each(|p| b.e(p));
                if places.len() < map.len() {
                    b.tokens(&map);
                }
                b.i(0);
                // the six main directions have codes of their own
                let most = ((1i64 << (how.bits - 1)) - 1) as f32;
                let mut list: Vec<[i32; 3]> = vec![];
                let codes: Vec<i32> = looks
                    .iter()
                    .map(|v| {
                        if let Some(k) = (0..3).find(|k| v[*k].abs() > 0.99999) {
                            return -1 - (2 * k as i32 + (v[k] < 0.0) as i32);
                        }
                        let q = v.map(|x| (x * most).round() as i32);
                        list.iter().position(|l| *l == q).unwrap_or_else(|| {
                            list.push(q);
                            list.len() - 1
                        }) as i32
                    })
                    .collect();
                b.i(102);
                b.i(100);
                b.i(-n);
                b.i(list.len() as i32);
                b.packed(list.iter().flatten().map(|v| *v as u32), how.bits);
                if list.len() < codes.len() {
                    b.tokens(&codes);
                }
                b.i(0);
                let w = 32 - strips.iter().map(|s| s.len()).max().unwrap_or(1).leading_zeros().saturating_sub(usize::BITS - 32);
                b.i(strips.len() as i32);
                b.i(w as i32);
                b.i(strips.len() as i32);
                b.packed(strips.iter().map(|s| s.len() as u32), w);
                b.i(0);
            }
        }
        Shape::Lines(lines, c) => {
            b.i(95);
            let n: usize = lines.iter().map(|l| l.len()).sum();
            count = (n - lines.len()) as i32;
            b.i(101);
            b.i(60);
            b.i(n as i32);
            if !how.plain {
                b.i(3 * n as i32);
            }
            for p in lines.iter().flatten() {
                grow(*p);
                b.e(p);
            }
            b.i(0);
            b.i(0);
            b.i(102);
            b.i(58);
            if how.plain {
                b.i(0);
                b.i(n as i32);
                (0..n).for_each(|_| b.d.extend(c));
                b.i(lines.len() as i32);
                lines.iter().for_each(|l| b.d.extend((l.len() as u16).to_le_bytes()));
                b.pad(4);
            } else {
                b.i(5634);
                b.i(-(n as i32));
                b.i(1);
                b.d.extend([c[3], c[2], c[1], c[0]]);
                b.tokens(&vec![0; n]);
                b.i(lines.len() as i32);
                b.i(16);
                b.i(lines.len() as i32);
                b.packed(lines.iter().map(|l| l.len() as u32), 16);
            }
        }
        Shape::Side { a, b: end, r } => {
            b.i(105);
            b.i(0x0003_0003);
            let d = unit(sub(*end, *a));
            let (u, v) = across(d);
            for p in [*a, *end, u, v] {
                b.e(&p);
            }
            b.e(&[*r]);
            count = 64;
            for p in [*a, *end] {
                for k in 0..3 {
                    // how far a circle reaches along an axis
                    let e = r * (1.0 - d[k] * d[k]).max(0.0).sqrt();
                    let mut q = p;
                    q[k] = p[k] - e;
                    grow(q);
                    q[k] = p[k] + e;
                    grow(q);
                }
            }
        }
        Shape::Disc { c, up, r } => {
            b.i(104);
            b.i(3);
            let d = unit(*up);
            let (u, v) = across(d);
            for p in [*c, u, v] {
                b.e(&p);
            }
            b.e(&[*r]);
            count = 32;
            for k in 0..3 {
                let e = r * (1.0 - d[k] * d[k]).max(0.0).sqrt();
                let mut q = *c;
                q[k] = c[k] - e;
                grow(q);
                q[k] = c[k] + e;
                grow(q);
            }
        }
    }
    b.pad(8);
    (b.d, count, [lo[0], lo[1], lo[2], hi[0], hi[1], hi[2]])
}

struct Writer {
    tree: Buf,
    /// Property tabs, in the order the tree asks for them; a few hundred in each piece
    props: Vec<(Buf, i32)>,
    shared: HashMap<u32, i32>,
    /// (number of the line in the tree, what stands there)
    puts: Vec<(i32, Put)>,
    line: i32,
}

impl Writer {
    fn collect(&mut self, n: &Nd) {
        for t in n.tabs.iter().filter(|t| t.share.is_none()) {
            if self.props.last().map_or(true, |p| p.1 >= 300) {
                self.props.push(Default::default());
            }
            if let Some((b, k)) = self.props.last_mut() {
                b.new(86);
                b.tab(t);
                *k += 1;
            }
        }
        n.kids.iter().for_each(|k| self.collect(k));
    }

    fn node(&mut self, n: &Nd) {
        self.line += 1;
        self.puts.extend(n.puts.iter().map(|p| (self.line, p.clone())));
        let leaf = n.from.is_none() && !n.group && n.kids.is_empty();
        let b = &mut self.tree;
        b.new(if n.from.is_some() { 32 } else if leaf { 22 } else { 53 });
        if n.from.is_some() {
            b.s("");
        }
        b.s(&n.name);
        b.key(&n.kind.0, &n.kind.1);
        b.i(n.flags);
        b.i(n.elem);
        b.i(n.tabs.len() as i32 + n.mat.is_some() as i32);
        for t in &n.tabs {
            match t.share {
                None => b.i(0),
                Some(k) => match self.shared.get(&k) {
                    Some(id) => b.old(*id),
                    None => {
                        let id = b.new(86);
                        b.tab(t);
                        self.shared.insert(k, id);
                    }
                },
            }
        }
        if let Some(m) = &n.mat {
            b.new(31);
            b.s(m);
            b.f(&[0.5; 15]);
        }
        if !leaf {
            b.i(n.kids.len() as i32);
            n.kids.iter().for_each(|k| self.node(k));
        }
        if let Some(f) = &n.from {
            self.tree.trailer(f);
        }
    }
}

/// Where each shape stands and how it looks.
fn pieces(puts: &[(i32, Put)], recs: &[(i32, [f32; 6])]) -> Vec<u8> {
    let mut b = Buf::default();
    let mut looks: HashMap<[u8; 4], i32> = HashMap::new();
    b.i(puts.len() as i32);
    for (line, p) in puts {
        let (count, bounds) = recs[p.shape];
        b.new(13);
        b.f(&[0.0]);
        b.i(count);
        b.i(0);
        b.i(0);
        b.i(*line);
        let t = match p.at {
            At::Free(t) => {
                b.i(0);
                t
            }
            At::Move(t) => {
                b.new(14);
                b.f(&t);
                t
            }
            At::Turn(t, q) => {
                b.new(15);
                b.f(&t);
                b.f(&q);
                t
            }
            At::Size(t, q, s) => {
                b.new(16);
                b.f(&t);
                b.f(&q);
                b.f(&[s]);
                t
            }
            At::Any(m, t) => {
                b.new(17);
                for r in m {
                    b.e(&r);
                    b.e(&[0.0]);
                }
                b.e(&[1.0]);
                b.f(&t);
                t
            }
        };
        match looks.get(&p.rgba) {
            Some(id) => b.old(*id),
            None => {
                let id = b.new(55);
                b.i(1);
                b.new(54);
                let c = p.rgba.map(|v| v as f32 / 255.0);
                b.e(&[c[0] * 0.3, c[1] * 0.3, c[2] * 0.3, c[0], c[1], c[2], 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.5, 1.0 - c[3]]);
                looks.insert(p.rgba, id);
            }
        }
        b.new(93);
        b.e(&bounds);
        b.f(&t);
        b.i(0);
        b.i(0);
        b.i(p.shape as i32 + 1);
    }
    b.d
}

/// The bytes of the file.
pub fn bytes(m: &Nwd) -> Vec<u8> {
    let mut w = Writer { tree: Buf::default(), props: vec![], shared: HashMap::new(), puts: vec![], line: 0 };
    m.top.iter().for_each(|n| w.collect(n));
    w.tree.i(w.props.len() as i32);
    for p in &w.props {
        w.tree.i(p.1);
    }
    // the root of everything has a number and nothing else
    w.tree.i(100);
    w.tree.objects = 1;
    w.tree.i(m.top.len() as i32);
    m.top.iter().for_each(|n| w.node(n));
    w.tree.i(1);
    w.tree.pad(8);

    // geometry: records one behind the other, cut into pieces without regard to where one ends
    let recs: Vec<(Vec<u8>, i32, [f32; 6])> = m.shapes.iter().map(|s| record(s, m)).collect();
    let all: Vec<u8> = recs.iter().flat_map(|r| r.0.iter().copied()).collect();
    let chunks: Vec<Vec<u8>> = all.chunks(60_000).map(zip).collect();
    let mut table = Buf::default();
    table.i(recs.len() as i32);
    table.i(chunks.len() as i32);
    chunks.iter().for_each(|c| table.i(c.len() as i32));
    recs.iter().for_each(|r| table.i(r.0.len() as i32));
    table.pad(8);

    // the whole model as a file of its own: its trailer tells the unit
    let mut part = Buf::default();
    part.new(32);
    part.s("");
    part.s(m.from.path.rsplit(['\\', '/']).next().unwrap_or(""));
    part.key("File", "LcOaPartition");
    part.i(0);
    part.i(0);
    part.i(0);
    part.trailer(&m.from);

    let mut out = HEAD.as_bytes().to_vec();
    // (name, start, length, bytes before the packed streams, length of the table behind them)
    let mut dir: Vec<(&str, usize, usize, i32, i32)> = vec![];
    let mut single = |out: &mut Vec<u8>, name, d: &[u8]| {
        let z = zip(d);
        dir.push((name, out.len(), z.len(), 0, 0));
        out.extend(z);
    };
    single(&mut out, "LcOpNwdPartition", &part.d);
    single(&mut out, "LcOpNwdLogicalHierarchy", &w.tree.d);
    single(&mut out, "LcOpNwdFragments", &pieces(&w.puts, &recs.iter().map(|r| (r.1, r.2)).collect::<Vec<_>>()));
    let mut several = |out: &mut Vec<u8>, name, streams: &[Vec<u8>], table: &[u8]| {
        let from = out.len();
        out.extend(65536i32.to_le_bytes());
        streams.iter().for_each(|s| out.extend(s));
        let t = zip(table);
        out.extend(&t);
        dir.push((name, from, out.len() - from, 4, t.len() as i32));
    };
    let props: Vec<Vec<u8>> = w.props.iter().map(|p| zip(&p.0.d)).collect();
    several(&mut out, "LcOaPartitionProps", &props, &[0; 8]);
    several(&mut out, "LcOpNwdGeometry", &chunks, &table.d);

    let mut b = Buf::default();
    b.i(-1);
    b.i(dir.len() as i32);
    for (name, off, len, a, t) in dir {
        b.s(&format!("LcOpDBCache\\{name}"));
        b.i(1);
        b.pad(8);
        b.d.extend((off as i64).to_le_bytes());
        b.d.extend((len as i64).to_le_bytes());
        b.i(a);
        b.i(t);
    }
    let at = out.len() as i64;
    out.extend(format!("#LcUStream-V1.1 binary double release utf8 navisworks:{} lizlib\n", m.version).as_bytes());
    out.extend([0; 7]);
    out.extend(zip(&b.d));
    out.extend([0; 8]);
    out.extend(at.to_le_bytes());
    out.extend(HEAD.as_bytes());
    out
}

// ---------------------------------------------------------------------------
// shapes
// ---------------------------------------------------------------------------

/// A block between two corners.
pub fn block(lo: [f32; 3], hi: [f32; 3]) -> Shape {
    prism(&[[lo[0], lo[1]], [hi[0], lo[1]], [hi[0], hi[1]], [lo[0], hi[1]]], lo[2], hi[2])
}

/// An outline (counter-clockwise from above) raised from `z0` to `z1`.
pub fn prism(p: &[[f32; 2]], z0: f32, z1: f32) -> Shape {
    let n = p.len();
    let pts = [z0, z1].iter().flat_map(|z| p.iter().map(|q| [q[0], q[1], *z])).collect();
    let mut faces: Vec<Vec<usize>> = (0..n).map(|i| vec![i, (i + 1) % n, (i + 1) % n + n, i + n]).collect();
    faces.push((0..n).rev().collect());
    faces.push((n..2 * n).collect());
    Shape::Solid(pts, faces)
}

#[cfg(test)]
mod tests {
    use super::super::{load, NwErr, NwModel, RecKind, Warn, PV};
    use super::*;

    fn leaf(name: &str, puts: Vec<Put>) -> Nd {
        Nd { name: name.into(), kind: ("Solid".into(), "LcRevitComposite".into()), puts, ..Default::default() }
    }
    fn put(shape: usize, at: At) -> Put {
        Put { shape, at, rgba: [200, 100, 50, 255] }
    }
    fn tab(name: &str, share: Option<u32>, props: Vec<(&str, &'static str, Val)>) -> Tab {
        Tab { name: name.into(), internal: "LcRevitData_Element", props: props.into_iter().map(|(a, b, v)| (a.to_string(), b, v)).collect(), share }
    }
    fn file(name: &str, unit: i32, lights: usize, short: bool, kids: Vec<Nd>) -> Nd {
        Nd { name: name.into(), kind: ("File".into(), "LcOaPartition".into()), from: Some(From { path: format!("C:\\models\\{name}"), loader: "nwexportrevit".into(), unit, lights, short }), kids, ..Default::default() }
    }
    fn model(top: Vec<Nd>, shapes: Vec<Shape>) -> Nwd {
        Nwd { top, shapes, from: From { path: "all.nwd".into(), loader: "lcodpnwd".into(), unit: 2, ..Default::default() }, version: 448, bits: 8, plain: false }
    }
    /// The corners of every triangle in the units of the file, piece by piece.
    fn soup(m: &NwModel) -> Vec<Vec<[[f64; 3]; 3]>> {
        m.frags
            .iter()
            .map(|f| {
                let r = &m.geos.recs[f.rec as usize];
                let (v, p) = (m.geos.verts(r), &m.poses[f.pose as usize]);
                if r.kind != RecKind::Tri {
                    return vec![];
                }
                m.geos.index(r).chunks_exact(3).map(|t| [0, 1, 2].map(|k| p.apply(v[t[k] as usize]))).collect()
            })
            .collect()
    }
    /// Volume inside a closed surface, negative when it is inside out.
    fn volume(t: &[[[f64; 3]; 3]]) -> f64 {
        t.iter().map(|[a, b, c]| a[0] * (b[1] * c[2] - b[2] * c[1]) + a[1] * (b[2] * c[0] - b[0] * c[2]) + a[2] * (b[0] * c[1] - b[1] * c[0])).sum::<f64>() / 6.0
    }

    #[test]
    fn a_strip_covers_its_polygon() {
        assert_eq!(strip(&[0, 1, 2]), [0, 1, 2]);
        assert_eq!(strip(&[0, 1, 2, 3]), [0, 1, 3, 2]);
        assert_eq!(strip(&[0, 1, 2, 3, 4]), [0, 1, 4, 2, 3]);
        assert_eq!(strip(&[0, 1, 2, 3, 4, 5]), [0, 1, 5, 2, 4, 3]);
    }

    #[test]
    fn every_way_to_place_a_shape_is_read_back() {
        let h = std::f64::consts::FRAC_1_SQRT_2;
        let quarter = [0.0, 0.0, h, h];
        let hexagon: Vec<[f32; 2]> = (0..6).map(|i| (std::f32::consts::TAU * i as f32 / 6.0).sin_cos()).map(|(s, c)| [c * 2.0, s * 2.0]).collect();
        let shapes = vec![
            block([0.0; 3], [1.0, 2.0, 3.0]),
            prism(&hexagon, 0.0, 4.0),
            Shape::Side { a: [0.0; 3], b: [0.0, 5.0, 0.0], r: 1.0 },
            Shape::Disc { c: [0.0; 3], up: [0.0, 0.0, 1.0], r: 1.5 },
            Shape::Lines(vec![vec![[0.0; 3], [1.0, 0.0, 0.0], [1.0, 1.0, 0.0]], vec![[0.0, 0.0, 9.0], [3.0, 0.0, 9.0]]], [10, 20, 30, 255]),
        ];
        let puts = vec![
            put(0, At::Free([10.0, 0.0, 0.0])),
            put(0, At::Move([20.0, 0.0, 0.0])),
            put(0, At::Turn([30.0, 0.0, 0.0], quarter)),
            put(0, At::Size([40.0, 0.0, 0.0], quarter, 2.0)),
            // twice as wide, and mirrored
            put(0, At::Any([[-2.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]], [50.0, 0.0, 0.0])),
            put(1, At::Move([60.0, 0.0, 0.0])),
            put(2, At::Move([70.0, 0.0, 0.0])),
            put(3, At::Move([80.0, 0.0, 0.0])),
            put(4, At::Move([90.0, 0.0, 0.0])),
        ];
        for (bits, plain) in [(8, false), (16, false), (16, true)] {
            let m = load(&bytes(&Nwd { bits, plain, ..model(vec![leaf("all", puts.clone())], shapes.clone()) })).unwrap();
            assert!(m.warns.is_empty(), "{:?}", m.warns);
            assert_eq!((m.version, m.unit_mm, m.frags.len(), m.nodes.len()), (448, Some(1.0), 9, 2));
            let s = soup(&m);
            let count: Vec<usize> = s.iter().map(|t| t.len()).collect();
            assert_eq!(count, [12, 12, 12, 12, 12, 20, 64, 32, 0], "{bits} {plain}");
            // a hexagon of radius 2 has an area of 6√3
            for (i, want) in [(0, 6.0), (1, 6.0), (2, 6.0), (3, 48.0), (4, -12.0), (5, 6.0 * 3f64.sqrt() * 4.0)] {
                assert!((volume(&s[i]) - want).abs() < 1e-3, "{i}: {} {want}", volume(&s[i]));
            }
            assert!(m.poses[m.frags[4].pose as usize].flip && !m.poses[m.frags[3].pose as usize].flip);
            let b = |i: usize| m.frag_box(&m.frags[i]);
            let near = |a: ([f64; 3], [f64; 3]), lo: [f64; 3], hi: [f64; 3]| (0..3).all(|k| (a.0[k] - lo[k]).abs() < 1e-3 && (a.1[k] - hi[k]).abs() < 1e-3);
            assert!(near(b(0), [10.0, 0.0, 0.0], [11.0, 2.0, 3.0]), "{:?}", b(0));
            assert!(near(b(2), [28.0, 0.0, 0.0], [30.0, 1.0, 3.0]), "{:?}", b(2));
            assert!(near(b(3), [36.0, 0.0, 0.0], [40.0, 2.0, 6.0]), "{:?}", b(3));
            assert!(near(b(4), [48.0, 0.0, 0.0], [50.0, 2.0, 3.0]), "{:?}", b(4));
            assert!(near(b(6), [69.0, 0.0, -1.0], [71.0, 5.0, 1.0]), "{:?}", b(6));
            let line = &m.geos.recs[m.frags[8].rec as usize];
            assert_eq!((line.kind, line.seg_count(), line.rgba), (RecKind::Line, 3, Some([10, 20, 30, 255])));
            // the surface looks the way it is turned: out of the body at every corner
            for f in &m.frags[..7] {
                let r = &m.geos.recs[f.rec as usize];
                let (v, n) = (m.geos.verts(r), m.geos.normals(r));
                for t in m.geos.index(r).chunks_exact(3) {
                    let [a, b, c] = [0, 1, 2].map(|k| v[t[k] as usize]);
                    let face = cross(sub(b, a), sub(c, a));
                    let look = n[t[0] as usize].map(|x| x as f32);
                    assert!(face[0] * look[0] + face[1] * look[1] + face[2] * look[2] > 0.0);
                }
            }
            assert_eq!(m.frags[0].rgba, [200, 100, 50, 255]);
        }
    }

    #[test]
    fn files_inside_files_keep_their_places() {
        let shapes = vec![block([0.0; 3], [1.0; 3])];
        let one = |n: &str| leaf(n, vec![put(0, At::Move([0.0; 3]))]);
        let level = |k: u32| tab("Level", Some(k), vec![("Name", "a", Val::Text(format!("L{k}"))), ("Elevation", "b", Val::Len(k as f64))]);
        // every way a file can end, before a sibling, before the end of the file around it, and last
        for ways in 0..16 {
            let short = |k: i32| ways >> k & 1 != 0;
            let mut many: Vec<Nd> = (0..700).map(|i| Nd { tabs: vec![tab("Element", None, vec![("Id", "i", Val::Int(i)), ("Mark", "m", Val::Text(format!("부재 {i}")))]), level(i as u32 % 2)], ..one(&format!("n{i}")) }).collect();
            many[3].flags = 1;
            let a = file("a.nwc", 2, 0, short(0), many);
            let b = file("b.nwc", 2, 2, short(1), vec![Nd { mat: Some("steel".into()), ..one("b1") }, Nd { group: true, ..one("empty") }]);
            let c = file("c.nwc", 2, 1, short(2), vec![one("c1")]);
            let mut around = file("site.nwd", 2, 3, short(3), vec![a, one("between"), b, c]);
            around.tabs = vec![level(0)];
            // an empty group has no shape of its own
            around.kids[2].kids[1].puts.clear();
            let m = load(&bytes(&model(vec![around, one("behind")], shapes.clone()))).unwrap();
            assert!(m.warns.is_empty(), "{ways}: {:?}", m.warns);
            let named: Vec<&str> = m.sources.iter().map(|s| m.name(s.node)).collect();
            assert_eq!(named, ["site.nwd", "a.nwc", "b.nwc", "c.nwc"], "{ways}");
            assert_eq!(m.sources[1].path, "C:\\models\\a.nwc");
            let top: Vec<&str> = m.children(0).map(|c| m.name(c)).collect();
            assert_eq!(top, ["site.nwd", "behind"]);
            assert_eq!(m.children(1).count(), 4);
            // 1 root, 6 beside the 700, 4 files and "between", "b1", "empty", "c1", "behind"
            assert_eq!((m.nodes.len(), m.frags.len()), (1 + 4 + 700 + 5, 704));
            assert_eq!(m.nodes.iter().filter(|n| n.hidden()).count(), 1);
            // each piece stands on the line with its name, and has the properties given to it
            for f in &m.frags {
                let name = m.name(f.node);
                if let Some(i) = name.strip_prefix('n').and_then(|n| n.parse::<i64>().ok()) {
                    let tabs = m.node_tabs(f.node);
                    assert_eq!(tabs.len(), 2);
                    let p = m.book.tab_props(tabs[0]);
                    assert_eq!(p[0].v, PV::Int(i));
                    let PV::Str(s) = p[1].v else { panic!() };
                    assert_eq!(m.book.s(s), format!("부재 {i}"));
                    assert_eq!(m.book.tab_props(tabs[1])[1].v, PV::Len((i % 2) as f64));
                } else {
                    assert!(["between", "b1", "c1", "behind"].contains(&name), "{name}");
                }
            }
            let b1 = m.nodes.iter().find(|n| m.book.s(n.name) == "b1").unwrap();
            assert_eq!(m.book.s(b1.mat), "steel");
        }
    }

    #[test]
    fn units_of_the_files_inside() {
        let shapes = vec![block([0.0; 3], [1.0; 3])];
        let one = || vec![leaf("x", vec![put(0, At::Move([0.0; 3]))])];
        let read = |a: i32, b: i32, own: i32, loader: &str| {
            let mut m = model(vec![file("a", a, 0, false, one()), file("b", b, 0, false, one())], shapes.clone());
            m.from.unit = own;
            m.from.loader = loader.into();
            let m = load(&bytes(&m)).unwrap();
            (m.unit_mm, m.warns.contains(&Warn::Units))
        };
        // what the whole model says counts; files of other units are worth a word
        assert_eq!(read(3, 3, 0, "lcodpnwd"), (Some(1000.0), false));
        assert_eq!(read(3, 2, 0, "lcodpnwd"), (Some(1000.0), true));
        // the name of a program that is not known is no hindrance
        assert_eq!(read(3, 3, 0, "SomethingNew"), (Some(1000.0), false));
        // it says nothing: the files do, when they agree
        assert_eq!(read(3, 3, -1, "lcodpnwd"), (Some(304.8), false));
        assert_eq!(read(3, 2, -1, "lcodpnwd"), (None, true));
    }

    #[test]
    fn files_of_other_units_that_lie_together() {
        // Navisworks scales each file to the unit of the whole: lying on one another they are
        // right, and only one lying apart from the other is worth a word
        let shapes = vec![block([0.0; 3], [1.0; 3])];
        let many = |x: f64| (0..30).map(|i| leaf(&format!("x{i}"), vec![put(0, At::Move([x + i as f64 * 2.0, 0.0, 0.0]))])).collect::<Vec<_>>();
        let warned = |b: f64| {
            let mut m = model(vec![file("a", 3, 0, false, many(5000.0)), file("b", 0, 0, false, many(b))], shapes.clone());
            m.from.unit = 0;
            let f = crate::nwlink::Loaded::read(&bytes(&m)).unwrap();
            assert!(f.info.items.len() >= 40, "{} elements", f.info.items.len());
            f.m.warns.contains(&Warn::Units)
        };
        assert!(!warned(5010.0));
        assert!(warned(16_400.0));
    }

    #[test]
    fn nothing_to_show_is_told() {
        assert_eq!(load(&bytes(&model(vec![], vec![]))).err(), Some(NwErr::Empty));
        assert_eq!(load(b"PK\x03\x04").err(), Some(NwErr::NotNw));
        assert_eq!(load(HEAD.as_bytes()).err(), Some(NwErr::Broken("directory".into())));
        let whole = bytes(&model(vec![leaf("x", vec![put(0, At::Move([0.0; 3]))])], vec![block([0.0; 3], [1.0; 3])]));
        assert!(load(&whole).is_ok());
        // the copy of the first line at the very end is not needed, all before it is
        for n in 0..whole.len() - HEAD.len() - 16 {
            assert!(load(&whole[..n]).is_err(), "{n}");
        }
        assert!(load(&whole[..whole.len() - 1]).is_ok());
    }
}
