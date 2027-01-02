//! The plan of a level as a CAD drawing (DXF).
//!
//! Written as ASCII R12, the one form every CAD program opens: millimetres, layer names of the
//! US National CAD Standard (A-WALL, M-DUCT-SUPP, ...), symbols as blocks, walls and ducts as
//! clean outlines. The same writer makes the example drawings that come with the program.

use crate::app::App;
use crate::i18n::{is_english, t};
use crate::model::*;
use crate::theme;
use eframe::egui::{self, vec2, Color32, Rect, RichText};
use std::collections::BTreeMap;
use std::fmt::Display;

pub type V = [f64; 2];

fn v(p: P2) -> V {
    [p.x as f64, p.y as f64]
}

fn add(a: V, b: V, k: f64) -> V {
    [a[0] + b[0] * k, a[1] + b[1] * k]
}

fn dot(a: V, b: V) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}

fn sub(a: V, b: V) -> V {
    [a[0] - b[0], a[1] - b[1]]
}

// ---------------------------------------------------------------------------
// the file
// ---------------------------------------------------------------------------

/// Drawn things: the model space, or the content of a block.
#[derive(Clone, Default)]
pub struct Ents {
    s: String,
    /// things per layer
    pub count: BTreeMap<String, usize>,
    bounds: Option<(V, V)>,
}

fn num(v: f64) -> String {
    let s = format!("{v:.4}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s.is_empty() || s == "-0" {
        "0".into()
    } else {
        s.into()
    }
}

/// Text for a DXF file: R12 is plain ASCII, everything else is written as `\U+XXXX`.
fn plain(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            'Ø' | '⌀' | 'ø' => o += "%%c",
            '°' => o += "%%d",
            '±' => o += "%%p",
            ' '..='~' => o.push(c),
            c if c.is_control() => o.push(' '),
            c if (c as u32) < 0x1_0000 => o += &format!("\\U+{:04X}", c as u32),
            _ => o.push('?'),
        }
    }
    o
}

/// Names of layers and blocks: A-Z, 0-9, '-', '_' (all that R12 allows).
pub fn symbol_name(s: &str) -> String {
    s.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c.to_ascii_uppercase() } else { '_' }).take(31).collect()
}

impl Ents {
    fn g(&mut self, code: i32, v: impl Display) {
        self.s += &format!("{code}\n{v}\n");
    }
    fn n(&mut self, code: i32, v: f64) {
        self.g(code, num(v));
    }
    fn at(&mut self, code: i32, p: V) {
        self.n(code, p[0]);
        self.n(code + 10, p[1]);
        self.g(code + 20, 0);
    }
    fn start(&mut self, kind: &str, layer: &str) {
        self.g(0, kind);
        self.g(8, layer);
        *self.count.entry(layer.to_string()).or_default() += 1;
    }
    fn seen(&mut self, p: V, r: f64) {
        let b = self.bounds.get_or_insert((p, p));
        for i in 0..2 {
            b.0[i] = b.0[i].min(p[i] - r);
            b.1[i] = b.1[i].max(p[i] + r);
        }
    }

    pub fn line(&mut self, layer: &str, a: V, b: V) {
        self.start("LINE", layer);
        self.at(10, a);
        self.at(11, b);
        self.seen(a, 0.0);
        self.seen(b, 0.0);
    }
    pub fn poly(&mut self, layer: &str, pts: &[V], closed: bool) {
        self.start("POLYLINE", layer);
        self.g(66, 1);
        self.at(10, [0.0, 0.0]);
        self.g(70, closed as i32);
        for p in pts {
            self.g(0, "VERTEX");
            self.g(8, layer);
            self.at(10, *p);
            self.seen(*p, 0.0);
        }
        self.g(0, "SEQEND");
        self.g(8, layer);
    }
    pub fn rect(&mut self, layer: &str, x0: f64, y0: f64, x1: f64, y1: f64) {
        self.poly(layer, &[[x0, y0], [x1, y0], [x1, y1], [x0, y1]], true);
    }
    pub fn circle(&mut self, layer: &str, c: V, r: f64) {
        self.start("CIRCLE", layer);
        self.at(10, c);
        self.n(40, r);
        self.seen(c, r);
    }
    /// Counter-clockwise from `a0` to `a1`, in degrees.
    pub fn arc(&mut self, layer: &str, c: V, r: f64, a0: f64, a1: f64) {
        self.start("ARC", layer);
        self.at(10, c);
        self.n(40, r);
        self.n(50, a0);
        self.n(51, a1);
        self.seen(c, r);
    }
    /// Text centred on `p`, turned by `rot` degrees.
    pub fn text(&mut self, layer: &str, p: V, h: f64, rot: f64, s: &str) {
        if s.trim().is_empty() {
            return;
        }
        self.start("TEXT", layer);
        self.at(10, p);
        self.n(40, h);
        self.g(1, plain(s));
        self.n(50, rot);
        self.g(7, "PLANBOM");
        self.g(72, 1);
        self.at(11, p);
        self.g(73, 2);
        self.seen(p, h);
    }
    pub fn insert(&mut self, layer: &str, block: &str, p: V, rot: f64, sx: f64, sy: f64) {
        self.start("INSERT", layer);
        self.g(2, block);
        self.at(10, p);
        self.n(41, sx);
        self.n(42, sy);
        self.g(43, 1);
        self.n(50, rot);
        self.seen(p, 0.0);
    }
}

/// A drawing being written.
pub struct Dxf {
    layers: Vec<(String, i32, &'static str)>,
    blocks: Vec<(String, Ents)>,
    pub body: Ents,
    /// drawing scale 1:n, for the length of dashes
    scale: f64,
}

impl Dxf {
    pub fn new(scale: f64) -> Dxf {
        Dxf { layers: vec![], blocks: vec![], body: Ents::default(), scale }
    }
    /// Declare a layer with an AutoCAD colour number.
    pub fn layer(&mut self, name: &str, color: i32, dashed: bool) {
        if !self.layers.iter().any(|l| l.0 == name) {
            self.layers.push((name.into(), color, if dashed { "CENTER" } else { "CONTINUOUS" }));
        }
    }
    /// Define a block once; draw on layer "0" so it takes the colour of the layer it is placed on.
    pub fn block(&mut self, name: &str, draw: impl FnOnce(&mut Ents)) {
        if !self.blocks.iter().any(|b| b.0 == name) {
            let mut e = Ents::default();
            draw(&mut e);
            self.blocks.push((name.into(), e));
        }
    }
    pub fn size(&self) -> V {
        self.body.bounds.map_or([0.0, 0.0], |(a, b)| sub(b, a))
    }

    pub fn finish(&self) -> String {
        let (lo, hi) = self.body.bounds.unwrap_or(([0.0; 2], [1000.0; 2]));
        let mut o = Ents::default();
        o.g(999, "PlanBOM - 1 drawing unit = 1 mm");
        // header
        o.g(0, "SECTION");
        o.g(2, "HEADER");
        o.g(9, "$ACADVER");
        o.g(1, "AC1009");
        o.g(9, "$INSBASE");
        o.at(10, [0.0, 0.0]);
        for (k, p) in [("$EXTMIN", lo), ("$EXTMAX", hi)] {
            o.g(9, k);
            o.at(10, p);
        }
        for (k, p) in [("$LIMMIN", lo), ("$LIMMAX", hi)] {
            o.g(9, k);
            o.n(10, p[0]);
            o.n(20, p[1]);
        }
        o.g(9, "$LTSCALE");
        o.n(40, self.scale * 0.3);
        o.g(9, "$TEXTSTYLE");
        o.g(7, "PLANBOM");
        o.g(9, "$LUNITS");
        o.g(70, 2);
        o.g(9, "$LUPREC");
        o.g(70, 0);
        o.g(0, "ENDSEC");
        // tables
        o.g(0, "SECTION");
        o.g(2, "TABLES");
        let table = |o: &mut Ents, name: &str, n: usize| {
            o.g(0, "TABLE");
            o.g(2, name);
            o.g(70, n);
        };
        // the view it opens with: everything
        table(&mut o, "VPORT", 1);
        let (w, h) = ((hi[0] - lo[0]).max(1.0), (hi[1] - lo[1]).max(1.0));
        o.g(0, "VPORT");
        o.g(2, "*ACTIVE");
        o.g(70, 0);
        for (code, p) in [(10, [0.0, 0.0]), (11, [1.0, 1.0]), (12, [(lo[0] + hi[0]) * 0.5, (lo[1] + hi[1]) * 0.5]), (13, [0.0, 0.0]), (14, [10.0, 10.0]), (15, [10.0, 10.0])] {
            o.n(code, p[0]);
            o.n(code + 10, p[1]);
        }
        for (code, z) in [(16, 1), (17, 0)] {
            o.g(code, 0);
            o.g(code + 10, 0);
            o.g(code + 20, z);
        }
        let aspect = 1.8;
        for (code, x) in [(40, (h * 1.06).max(w * 1.06 / aspect)), (41, aspect), (42, 50.0), (43, 0.0), (44, 0.0), (50, 0.0), (51, 0.0)] {
            o.n(code, x);
        }
        for (code, x) in [(71, 0), (72, 1000), (73, 1), (74, 3), (75, 0), (76, 0), (77, 0), (78, 0)] {
            o.g(code, x);
        }
        o.g(0, "ENDTAB");
        table(&mut o, "LTYPE", 2);
        for (name, text, dashes) in [("CONTINUOUS", "Solid line", &[][..]), ("CENTER", "Center ____ _ ____ _ ____", &[31.75, -6.35, 6.35, -6.35][..])] {
            o.g(0, "LTYPE");
            o.g(2, name);
            o.g(70, 0);
            o.g(3, text);
            o.g(72, 65);
            o.g(73, dashes.len());
            o.n(40, dashes.iter().map(|d: &f64| d.abs()).sum());
            for d in dashes {
                o.n(49, *d);
            }
        }
        o.g(0, "ENDTAB");
        table(&mut o, "LAYER", self.layers.len() + 1);
        for (name, color, lt) in [("0".to_string(), 7, "CONTINUOUS")].iter().chain(&self.layers) {
            o.g(0, "LAYER");
            o.g(2, name);
            o.g(70, 0);
            o.g(62, color);
            o.g(6, lt);
        }
        o.g(0, "ENDTAB");
        table(&mut o, "STYLE", 2);
        for (name, font) in [("STANDARD", "txt"), ("PLANBOM", "malgun.ttf")] {
            o.g(0, "STYLE");
            o.g(2, name);
            o.g(70, 0);
            o.g(40, 0);
            o.g(41, 1);
            o.g(50, 0);
            o.g(71, 0);
            o.g(42, 2.5);
            o.g(3, font);
            o.g(4, "");
        }
        o.g(0, "ENDTAB");
        o.g(0, "ENDSEC");
        // symbols
        o.g(0, "SECTION");
        o.g(2, "BLOCKS");
        for (name, e) in &self.blocks {
            o.g(0, "BLOCK");
            o.g(8, 0);
            o.g(2, name);
            o.g(70, 0);
            o.at(10, [0.0, 0.0]);
            o.g(3, name);
            o.s += &e.s;
            o.g(0, "ENDBLK");
            o.g(8, 0);
        }
        o.g(0, "ENDSEC");
        o.g(0, "SECTION");
        o.g(2, "ENTITIES");
        o.s += &self.body.s;
        o.g(0, "ENDSEC");
        o.g(0, "EOF");
        // DXF files have Windows line ends
        o.s.replace('\n', "\r\n")
    }
}

// ---------------------------------------------------------------------------
// clean outlines
// ---------------------------------------------------------------------------

fn centre(q: &[V; 4]) -> V {
    [(q[0][0] + q[1][0] + q[2][0] + q[3][0]) * 0.25, (q[0][1] + q[1][1] + q[2][1] + q[3][1]) * 0.25]
}

/// Direction, length and outward normal of side `k`.
fn side(q: &[V; 4], k: usize) -> (V, V, f64, V) {
    let (a, b) = (q[k], q[(k + 1) % 4]);
    let d = sub(b, a);
    let l = d[0].hypot(d[1]);
    let u = if l > 1e-9 { [d[0] / l, d[1] / l] } else { [1.0, 0.0] };
    let mut n = [u[1], -u[0]];
    if dot(n, sub(a, centre(q))) < 0.0 {
        n = [-n[0], -n[1]];
    }
    (a, u, l, n)
}

/// The part of the line `p + u·s`, 0 ≤ s ≤ l, that lies inside `q`.
fn inside(p: V, u: V, l: f64, q: &[V; 4]) -> Option<(f64, f64)> {
    let (mut s0, mut s1) = (0.0f64, l);
    for k in 0..4 {
        let (a, _, _, n) = side(q, k);
        let (d, v) = (dot(sub(p, a), n), dot(u, n));
        if v.abs() < 1e-7 {
            if d > 0.0 {
                return None;
            }
        } else if v > 0.0 {
            s1 = s1.min(-d / v);
        } else {
            s0 = s0.max(-d / v);
        }
    }
    (s1 - s0 > 0.01).then_some((s0, s1))
}

/// Outline of overlapping rectangles taken together: every side, without the parts that lie in
/// another one. `hides(i, j)`: can `j` cover the sides of `i`?
pub fn outline(rects: &[[V; 4]], hides: &dyn Fn(usize, usize) -> bool) -> Vec<(V, V)> {
    /// a side counts as covered when the strip just outside it is
    const OUT: f64 = 0.5;
    let boxes: Vec<(V, V)> = rects.iter().map(|q| crate::cad::bounds(q)).collect();
    let mut out = vec![];
    for (i, r) in rects.iter().enumerate() {
        for k in 0..4 {
            let (a, u, l, n) = side(r, k);
            if l < OUT {
                continue;
            }
            let p = add(a, n, OUT);
            let mut hid: Vec<(f64, f64)> = vec![];
            for (j, q) in rects.iter().enumerate() {
                let (b, c) = (&boxes[i], &boxes[j]);
                let apart = c.0[0] > b.1[0] + 1.0 || c.1[0] < b.0[0] - 1.0 || c.0[1] > b.1[1] + 1.0 || c.1[1] < b.0[1] - 1.0;
                if i != j && !apart && hides(i, j) {
                    hid.extend(inside(p, u, l, q));
                }
            }
            hid.sort_by(|x, y| x.0.total_cmp(&y.0));
            let mut at = 0.0;
            for (s0, s1) in hid.into_iter().chain([(l, l)]) {
                if s0 > at + OUT {
                    out.push((add(a, u, at), add(a, u, s0)));
                }
                at = s1.max(at);
            }
        }
    }
    join_lines(out)
}

/// Lines on top of each other, or end to end, become one.
fn join_lines(v: Vec<(V, V)>) -> Vec<(V, V)> {
    use std::f64::consts::PI;
    // direction, distance from the origin, from, to
    let mut l: Vec<(f64, f64, f64, f64)> = v
        .iter()
        .map(|(a, b)| {
            let mut g = (b[1] - a[1]).atan2(b[0] - a[0]).rem_euclid(PI);
            if g > PI - 1e-5 {
                g -= PI;
            }
            for q in [0.0, PI * 0.25, PI * 0.5, PI * 0.75] {
                if (g - q).abs() < 1e-5 {
                    g = q;
                }
            }
            let (u, n) = ([g.cos(), g.sin()], [-g.sin(), g.cos()]);
            let (s0, s1) = (dot(*a, u), dot(*b, u));
            (g, (dot(*a, n) + dot(*b, n)) * 0.5, s0.min(s1), s0.max(s1))
        })
        .collect();
    l.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)).then(a.2.total_cmp(&b.2)));
    let mut out = vec![];
    let mut k = 0;
    while k < l.len() {
        let mut e = k + 1;
        while e < l.len() && l[e].0 - l[k].0 < 1e-5 && l[e].1 - l[k].1 < 0.3 {
            e += 1;
        }
        let (u, n) = ([l[k].0.cos(), l[k].0.sin()], [-l[k].0.sin(), l[k].0.cos()]);
        let off = l[k].1;
        let at = |s: f64| [u[0] * s + n[0] * off, u[1] * s + n[1] * off];
        let mut g: Vec<(f64, f64)> = l[k..e].iter().map(|q| (q.2, q.3)).collect();
        g.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut cur = g[0];
        for q in &g[1..] {
            if q.0 <= cur.1 + 0.6 {
                cur.1 = cur.1.max(q.1);
            } else {
                out.push((at(cur.0), at(cur.1)));
                cur = *q;
            }
        }
        out.push((at(cur.0), at(cur.1)));
        k = e;
    }
    out
}

// ---------------------------------------------------------------------------
// a level of the project
// ---------------------------------------------------------------------------

/// Layer of a category: (name, AutoCAD colour).
fn duct_layer(s: DuctSys) -> (&'static str, i32) {
    match s {
        DuctSys::Supply => ("M-DUCT-SUPP", 5),
        DuctSys::Return => ("M-DUCT-RETN", 6),
        DuctSys::Exhaust => ("M-DUCT-EXHS", 3),
    }
}

fn term_layer(s: DuctSys) -> (&'static str, i32) {
    match s {
        DuctSys::Supply => ("M-DIFF-SUPP", 5),
        DuctSys::Return => ("M-DIFF-RETN", 6),
        DuctSys::Exhaust => ("M-DIFF-EXHS", 3),
    }
}

fn pipe_layer(s: PipeSys) -> (&'static str, i32) {
    match s {
        PipeSys::HwSupply => ("M-PIPE-CHWS", 210),
        PipeSys::HwReturn => ("M-PIPE-CHWR", 150),
        PipeSys::ColdWater => ("P-PIPE-DCW", 94),
        PipeSys::HotWater => ("P-PIPE-DHW", 30),
        PipeSys::Sanitary => ("P-PIPE-SANR", 34),
        PipeSys::Fire => ("F-PIPE-FIRE", 1),
    }
}

/// Angle in degrees that keeps writing upright.
fn upright(d: P2) -> f64 {
    let mut g = (d.y as f64).atan2(d.x as f64).to_degrees();
    if g > 90.01 {
        g -= 180.0;
    } else if g <= -89.99 {
        g += 180.0;
    }
    g
}

/// A door from its first hinge at 0,0: open leaves along y, the closed door along x.
/// Wide doors have two leaves.
pub fn door_swing(b: &mut Ents, wide: f64) {
    if door_leaves(wide as f32) == 2 {
        let r = wide * 0.5;
        b.line("0", [0.0, 0.0], [0.0, r]);
        b.arc("0", [0.0, 0.0], r, 0.0, 90.0);
        b.line("0", [wide, 0.0], [wide, r]);
        b.arc("0", [wide, 0.0], r, 90.0, 180.0);
    } else {
        b.line("0", [0.0, 0.0], [0.0, wide]);
        b.arc("0", [0.0, 0.0], wide, 0.0, 90.0);
    }
}

/// A finished drawing and what is in it.
pub struct Plan {
    pub text: String,
    pub size: V,
    /// layer, things on it
    pub layers: Vec<(String, usize)>,
    pub cats: Vec<(Cat, usize)>,
}

/// Draw the elements of a level that `show` accepts, at 1:`scale`.
pub fn plan(proj: &Project, joins: &Joins, level: usize, title: &str, scale: f32, show: &dyn Fn(&Element) -> bool) -> Plan {
    let mm = |paper: f32| (paper * scale) as f64;
    let els: Vec<&Element> = proj.elements.iter().filter(|e| (e.level == level || e.cat() == Cat::Grid) && show(e)).collect();
    let mut d = Dxf::new(scale as f64);
    let mut cats: Vec<(Cat, usize)> = Cat::ALL.iter().map(|c| (*c, els.iter().filter(|e| e.cat() == *c).count())).collect();
    cats.retain(|c| c.1 > 0);
    let ext = |e: &Element| joins.ext.get(&e.id).copied().unwrap_or((0.0, 0.0));
    let quad = |q: [P2; 4]| [v(q[0]), v(q[1]), v(q[2]), v(q[3])];
    // a size label that fits along its run
    let fit = |s: &str, len: f32, tall: f64| (mm(1.8).min(tall)).min(len as f64 / (s.chars().count() as f64 * 0.95).max(1.0));
    // room tags beside the ducts, as on screen
    let tags = crate::tags::room_tags(proj, joins, &crate::tags::Sheet { scale, px: f32::INFINITY, flows: true }, vec![], &|e| e.level == level && show(e));

    // grids
    for e in &els {
        if let Kind::Grid { a, b, label } = &e.kind {
            d.layer("A-GRID", 1, true);
            d.body.line("A-GRID", v(*a), v(*b));
            let u = (*b - *a).norm();
            let r = 4.5 * scale;
            for c in [*a - u * r, *b + u * r] {
                d.body.circle("A-GRID", v(c), r as f64);
                d.body.text("A-GRID", v(c), mm(4.0), 0.0, label);
            }
        }
    }

    // walls: the pieces between their openings, joined into one outline
    let mut rects = vec![];
    for e in &els {
        let Kind::Wall { a, b, t, .. } = &e.kind else { continue };
        let (ea, eb) = ext(e);
        let len = a.dist(*b);
        let u = (*b - *a).norm();
        let mut cut: Vec<(f32, f32)> = els
            .iter()
            .filter_map(|o| match &o.kind {
                Kind::Door { host, d, w, .. } | Kind::Window { host, d, w, .. } if *host == e.id => Some((d - w * 0.5, d + w * 0.5)),
                _ => None,
            })
            .collect();
        cut.sort_by(|x, y| x.0.total_cmp(&y.0));
        let mut s = -ea;
        for (c0, c1) in cut.into_iter().chain([(len + eb, len + eb)]) {
            if c0 > s + 1.0 {
                rects.push(quad(band(*a + u * s, *a + u * c0.min(len + eb), *t, 0.0, 0.0)));
            }
            s = s.max(c1);
        }
    }
    if !rects.is_empty() {
        d.layer("A-WALL", 7, false);
        for (a, b) in outline(&rects, &|_, _| true) {
            d.body.line("A-WALL", a, b);
        }
    }

    // doors and windows
    for e in &els {
        let (Kind::Door { host, d: at, w, h, .. } | Kind::Window { host, d: at, w, h, .. }) = &e.kind else { continue };
        let Some((c, dir, th, _)) = proj.host_frame(*host, *at) else { continue };
        let rot = (dir.y as f64).atan2(dir.x as f64).to_degrees();
        let wide = *w as f64;
        if let Kind::Door { flip, .. } = &e.kind {
            let name = symbol_name(&format!("DOOR_{w:.0}x{h:.0}"));
            d.layer("A-DOOR", 3, false);
            d.block(&name, |b| door_swing(b, wide));
            let n = if *flip { -dir.perp() } else { dir.perp() };
            let hinge = c - dir * (*w * 0.5) + n * (th * 0.5);
            d.body.insert("A-DOOR", &name, v(hinge), rot, 1.0, if *flip { -1.0 } else { 1.0 });
        } else {
            let name = symbol_name(&format!("WINDOW_{w:.0}x{h:.0}"));
            d.layer("A-GLAZ", 4, false);
            // drawn for a wall 1 mm thick, stretched to its own
            d.block(&name, |b| {
                for y in [-0.5, -0.1, 0.1, 0.5] {
                    b.line("0", [-wide * 0.5, y], [wide * 0.5, y]);
                }
            });
            d.body.insert("A-GLAZ", &name, v(c), rot, 1.0, th as f64);
        }
    }

    for e in &els {
        if let Kind::Column { p, w, d: dep, .. } = &e.kind {
            d.layer("A-COLS", 8, false);
            let q = quad(rect_corners(*p, *w, *dep, 0.0));
            d.body.poly("A-COLS", &q, true);
        }
    }

    // ducts and trays: outlines per system; ducts that pass above each other stay apart
    let mut runs: BTreeMap<&'static str, (i32, Vec<[V; 4]>, Vec<(f32, f32)>)> = BTreeMap::new();
    for e in &els {
        let (layer, color, a, b, w, h, z, label) = match &e.kind {
            Kind::Duct { a, b, w, h, z, sys } => (duct_layer(*sys).0, duct_layer(*sys).1, a, b, w, h, z, format!("{w:.0}x{h:.0}")),
            Kind::Tray { a, b, w, h, z, .. } => ("E-TRAY", 32, a, b, w, h, z, format!("{w:.0}x{h:.0}")),
            _ => continue,
        };
        let (ea, eb) = ext(e);
        let r = runs.entry(layer).or_insert((color, vec![], vec![]));
        r.1.push(quad(band(*a, *b, *w, ea, eb)));
        r.2.push((*z, *h));
        d.layer(layer, color, false);
        let ts = fit(&label, a.dist(*b), *w as f64 * 0.6);
        if ts >= 40.0 {
            d.body.text(layer, v(a.lerp(*b, 0.5)), ts, upright(*b - *a), &label);
        }
        if let Kind::Duct { .. } = &e.kind {
            let sm = crate::autoroute::duct_sheet_metal_spec(*w, *h, a.dist(*b));
            let s_label = format!("{:.1}T {:.1}m2 {:.1}kg", sm.thickness_mm, sm.area_m2, sm.weight_kg);
            let s_ts = fit(&s_label, a.dist(*b), (*w as f64 * 0.35).max(40.0));
            if s_ts >= 35.0 {
                d.layer("M-DUCT-SHEET", 4, false);
                let g = upright(*b - *a);
                let down = [g.to_radians().sin(), -g.to_radians().cos()];
                d.body.text("M-DUCT-SHEET", add(v(a.lerp(*b, 0.5)), down, *w as f64 * 0.55 + s_ts * 0.8), s_ts, g, &s_label);
            }
        }
    }
    for (layer, (_, rects, z)) in &runs {
        for (a, b) in outline(rects, &|i, j| (z[i].0 - z[j].0).abs() < (z[i].1 + z[j].1) * 0.5) {
            d.body.line(layer, a, b);
        }
    }

    // pipes: centre lines with their size
    for e in &els {
        let Kind::Pipe { a, b, dia, sys, .. } = &e.kind else { continue };
        let (layer, color) = pipe_layer(*sys);
        d.layer(layer, color, false);
        d.body.line(layer, v(*a), v(*b));
        let label = format!("{dia:.0}A");
        let ts = fit(&label, a.dist(*b), f64::MAX);
        if ts >= 40.0 {
            let g = upright(*b - *a);
            let up = [-g.to_radians().sin(), g.to_radians().cos()];
            d.body.text(layer, add(v(a.lerp(*b, 0.5)), up, ts * 0.9), ts, g, &label);
        }
    }

    // symbols
    for e in &els {
        let boxed = |b: &mut Ents, w: f64, h: f64, both: bool| {
            let (x, y) = (w * 0.5, h * 0.5);
            b.rect("0", -x, -y, x, y);
            b.line("0", [-x, -y], [x, y]);
            if both {
                b.line("0", [-x, y], [x, -y]);
            }
        };
        match &e.kind {
            Kind::Terminal { p, size, flow, sys, .. } => {
                let (layer, color) = term_layer(*sys);
                d.layer(layer, color, false);
                let code = match sys {
                    DuctSys::Supply => "DIFF_SA",
                    DuctSys::Return => "GRILLE_RA",
                    DuctSys::Exhaust => "GRILLE_EA",
                };
                let name = symbol_name(&format!("{code}_{size:.0}"));
                let (o, i) = (*size as f64 * 0.5, *size as f64 * 0.275);
                d.block(&name, |b| {
                    b.rect("0", -o, -o, o, o);
                    b.rect("0", -i, -i, i, i);
                    for (x, y) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
                        b.line("0", [x * o, y * o], [x * i, y * i]);
                    }
                });
                d.body.insert(layer, &name, v(*p), 0.0, 1.0, 1.0);
                d.layer("M-ANNO-TEXT", 7, false);
                let s = if e.mark.is_empty() { format!("{flow:.0} CMH") } else { format!("{} {flow:.0} CMH", e.mark) };
                d.body.text("M-ANNO-TEXT", [p.x as f64, p.y as f64 - o - mm(1.6)], mm(1.6), 0.0, &s);
            }
            Kind::Sprinkler { p, .. } => {
                d.layer("F-SPRN", 1, false);
                d.block("SPRINKLER", |b| {
                    b.circle("0", [0.0, 0.0], 110.0);
                    b.line("0", [-110.0, 0.0], [110.0, 0.0]);
                    b.line("0", [0.0, -110.0], [0.0, 110.0]);
                });
                d.body.insert("F-SPRN", "SPRINKLER", v(*p), 0.0, 1.0, 1.0);
            }
            Kind::Light { p, w, d: dep, rot, .. } => {
                d.layer("E-LITE", 40, false);
                let name = symbol_name(&format!("LIGHT_{w:.0}x{dep:.0}"));
                d.block(&name, |b| boxed(b, *w as f64, *dep as f64, true));
                d.body.insert("E-LITE", &name, v(*p), (*rot as f64).to_degrees(), 1.0, 1.0);
            }
            Kind::Panel { p, w, d: dep, rot, name: label, .. } => {
                d.layer("E-PANL", 12, false);
                let name = symbol_name(&format!("PANEL_{w:.0}x{dep:.0}"));
                d.block(&name, |b| boxed(b, *w as f64, *dep as f64, false));
                d.body.insert("E-PANL", &name, v(*p), (*rot as f64).to_degrees(), 1.0, 1.0);
                d.layer("E-ANNO-TEXT", 7, false);
                d.body.text("E-ANNO-TEXT", [p.x as f64, p.y as f64 - w.max(*dep) as f64 * 0.5 - mm(2.0)], mm(2.0), 0.0, label);
            }
            Kind::Equip { p, w, d: dep, rot, et, name: label, .. } => {
                d.layer("M-EQPM", 3, false);
                let name = match et {
                    EquipType::Ahu => format!("AHU_{w:.0}x{dep:.0}"),
                    EquipType::Fcu => format!("FCU_{w:.0}x{dep:.0}"),
                    EquipType::Fan => format!("FAN_{w:.0}x{dep:.0}"),
                    EquipType::Pump => format!("PUMP_{w:.0}x{dep:.0}"),
                    EquipType::Chiller => format!("CHILLER_{w:.0}x{dep:.0}"),
                    EquipType::Custom(id) => format!("PART_{id}"),
                };
                let name = symbol_name(&name);
                let part = match et {
                    EquipType::Custom(id) => crate::parts::cached(*id).filter(|m| !m.empty),
                    _ => None,
                };
                d.block(&name, |b| match part {
                    Some(m) => {
                        let mut n = 0;
                        for f in m.plan(p2(0.0, 0.0), 0.0) {
                            for l in &f.lines {
                                b.line("0", v(l[0]), v(l[1]));
                                n += 1;
                            }
                        }
                        if n == 0 {
                            boxed(b, *w as f64, *dep as f64, false);
                        }
                    }
                    None => boxed(b, *w as f64, *dep as f64, true),
                });
                d.body.insert("M-EQPM", &name, v(*p), (*rot as f64).to_degrees(), 1.0, 1.0);
                d.layer("M-ANNO-TEXT", 7, false);
                let low = rect_corners(*p, *w, *dep, *rot).iter().map(|q| q.y).fold(f32::MAX, f32::min) as f64;
                d.body.text("M-ANNO-TEXT", [p.x as f64, low - mm(2.0)], mm(2.5), 0.0, label);
            }
            Kind::Room { a, b, name, num } => {
                d.layer("A-AREA-IDEN", 2, false);
                let c = v(a.lerp(*b, 0.5) + tags.get(&e.id).copied().unwrap_or_default());
                let area = (b.x - a.x).abs() as f64 * (b.y - a.y).abs() as f64 / 1.0e6;
                d.body.text("A-AREA-IDEN", [c[0], c[1] + mm(3.6)], mm(2.6), 0.0, name);
                d.body.text("A-AREA-IDEN", c, mm(2.2), 0.0, num);
                d.body.text("A-AREA-IDEN", [c[0], c[1] - mm(3.4)], mm(2.0), 0.0, &format!("{area:.2} m²"));
            }
            Kind::Dim { a, b, off } => {
                d.layer("A-ANNO-DIMS", 2, false);
                let l = "A-ANNO-DIMS";
                let u = (*b - *a).norm();
                let n = u.perp();
                let (da, db) = (*a + n * *off, *b + n * *off);
                let s = off.signum() * scale;
                d.body.line(l, v(*a + n * (1.5 * s)), v(da + n * (2.0 * s)));
                d.body.line(l, v(*b + n * (1.5 * s)), v(db + n * (2.0 * s)));
                d.body.line(l, v(da - u * (2.0 * scale)), v(db + u * (2.0 * scale)));
                let k = (u + n).norm() * (1.4 * scale);
                for q in [da, db] {
                    d.body.line(l, v(q - k), v(q + k));
                }
                let g = upright(u);
                let up = [-g.to_radians().sin(), g.to_radians().cos()];
                d.body.text(l, add(v(da.lerp(db, 0.5)), up, mm(2.2)), mm(2.5), g, &fmt_len(a.dist(*b)));
            }
            Kind::Text { p, s, size } => {
                d.layer("A-ANNO-TEXT", 7, false);
                d.body.text("A-ANNO-TEXT", v(*p), mm(*size), 0.0, s);
            }
            _ => {}
        }
    }

    // title under the plan
    if let Some((lo, hi)) = d.body.bounds {
        d.layer("A-ANNO-TEXT", 7, false);
        d.body.text("A-ANNO-TEXT", [(lo[0] + hi[0]) * 0.5, lo[1] - mm(12.0)], mm(5.0), 0.0, &format!("{title}   S = 1:{scale:.0}"));
    }
    Plan { text: d.finish(), size: d.size(), layers: d.body.count.iter().map(|(k, n)| (k.clone(), *n)).collect(), cats }
}

// ---------------------------------------------------------------------------
// window
// ---------------------------------------------------------------------------

#[derive(Default)]
pub struct DxfUi {
    pub open: bool,
    /// everything on the level, not only what the view shows
    pub all: bool,
    /// what `made` was drawn from
    stamp: String,
    pub made: Option<Plan>,
    pub msg: String,
}

impl App {
    /// Open "export plan" for the current view.
    pub fn export_dxf(&mut self) {
        self.dxf.open = true;
        self.dxf.msg.clear();
        self.dxf_refresh();
    }

    pub fn dxf_refresh(&mut self) {
        self.ensure_joins();
        let v = self.view();
        let stamp = format!("{}|{}|{}|{}|{:?}|{}|{}", self.rev, self.cur_view, v.scale, self.dxf.all, v.hidden, self.hidden_stamp(), is_english());

        if stamp == self.dxf.stamp && self.dxf.made.is_some() {
            return;
        }
        let all = self.dxf.all;
        let p = plan(&self.proj, &self.joins, v.level, &v.name, v.scale as f32, &|e| all || (v.shows(e.cat()) && !self.temp_hidden.contains(&e.id)));
        self.dxf.made = Some(p);
        self.dxf.stamp = stamp;
    }

    pub fn dxf_window(&mut self, ctx: &egui::Context) {
        if !self.dxf.open {
            return;
        }
        self.dxf_refresh();
        let v = self.view();
        let name = format!("{} · 1:{}", v.name, v.scale);
        let mut open = true;
        let mut save = false;
        let mut rect = Rect::NOTHING;
        let st = &mut self.dxf;
        egui::Window::new(t("평면 DXF 내보내기", "Export plan (DXF)")).id(egui::Id::new("dxf_out")).open(&mut open).collapsible(false).resizable(false).default_pos([430.0, 200.0]).show(ctx, |ui| {
            ui.set_width(390.0);
            ui.label(RichText::new(name).strong());
            ui.horizontal(|ui| {
                ui.radio_value(&mut st.all, false, t("이 뷰에 보이는 것만", "Only what this view shows"));
                ui.radio_value(&mut st.all, true, t("이 층의 모든 것", "Everything on this level"));
            });
            ui.add_space(4.0);
            let Some(p) = &st.made else { return };
            if p.cats.is_empty() {
                ui.label(RichText::new(t("내보낼 것이 없습니다.", "There is nothing to export.")).color(theme::TEXT_DIM));
            } else {
                let list = p.cats.iter().map(|(c, n)| format!("{} {n}", c.name())).collect::<Vec<_>>().join(" · ");
                ui.label(list);
                ui.label(RichText::new(format!("{:.1} × {:.1} m · {} {} · {:.0} KB", p.size[0] / 1000.0, p.size[1] / 1000.0, t("레이어", "layers"), p.layers.len(), p.text.len() as f64 / 1024.0)).color(theme::TEXT_DIM));
                egui::CollapsingHeader::new(t("레이어 보기", "Show the layers")).id_salt("dxf_layers").show(ui, |ui| {
                    egui::ScrollArea::vertical().max_height(180.0).show(ui, |ui| {
                        egui::Grid::new("dxf_layer_grid").num_columns(2).striped(true).spacing([24.0, 2.0]).show(ui, |ui| {
                            for (l, n) in &p.layers {
                                ui.label(RichText::new(l).monospace());
                                ui.label(n.to_string());
                                ui.end_row();
                            }
                        });
                    });
                });
            }
            ui.add_space(4.0);
            ui.label(
                RichText::new(t(
                    "단위는 mm이고, 거의 모든 CAD가 여는 R12 DXF입니다. 문·창·기구는 블록, 벽·덕트는 외곽선으로 들어갑니다. 링크한 CAD 도면은 넣지 않습니다.",
                    "Millimetres, as an R12 DXF that nearly every CAD program opens. Doors, windows and fixtures are blocks, walls and ducts are outlines. Linked CAD drawings are left out.",
                ))
                .small()
                .color(theme::TEXT_DIM),
            );
            ui.add_space(6.0);
            let r = crate::aibom::icon_button(ui, crate::icons::Icon::ExportDxf, !p.cats.is_empty(), t("DXF로 저장...", "Save as DXF..."), true, vec2(150.0, 28.0));
            rect = r.rect;
            save = r.clicked();
            if !st.msg.is_empty() {
                ui.label(RichText::new(&st.msg).color(Color32::from_rgb(0x1E, 0x7A, 0x3A)));
            }
        });
        self.marks.insert("dxf_save", rect);
        if !open {
            self.dxf.open = false;
        }
        if save {
            let file = format!("{}.dxf", self.view().name.replace(['/', '\\', ':', '*', '?', '"', '<', '>', '|'], "_"));
            let text = self.dxf.made.as_ref().map(|p| p.text.clone()).unwrap_or_default();
            if self.save_file(t("평면을 DXF로 내보내기", "Export the plan as DXF"), &file, ("DXF", &["dxf"]), text.as_bytes()).is_some() {
                self.dxf.msg = self.status.clone();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(x0: f64, y0: f64, x1: f64, y1: f64) -> [V; 4] {
        [[x0, y0], [x1, y0], [x1, y1], [x0, y1]]
    }
    fn total(v: &[(V, V)]) -> f64 {
        v.iter().map(|(a, b)| (a[0] - b[0]).hypot(a[1] - b[1])).sum()
    }

    #[test]
    fn outlines_of_joined_rectangles_have_no_inner_lines() {
        // one rectangle: its own sides
        assert_eq!(outline(&[r(0.0, 0.0, 100.0, 50.0)], &|_, _| true).len(), 4);
        // a T: the branch runs to the far face of the main one
        let v = outline(&[r(0.0, 0.0, 1000.0, 200.0), r(400.0, 0.0, 600.0, 900.0)], &|_, _| true);
        // around: 1000 + 200 + 400 + 700 + 200 + 700 + 400 + 200
        assert!((total(&v) - 3800.0).abs() < 1.0, "{v:?}");
        assert_eq!(v.len(), 8, "{v:?}");
        // end to end, same width: one long rectangle
        let v = outline(&[r(0.0, 0.0, 500.0, 200.0), r(500.0, 0.0, 900.0, 200.0)], &|_, _| true);
        assert_eq!((v.len(), total(&v).round() as i64), (4, 2200), "{v:?}");
        // not allowed to hide each other: both stay whole
        let v = outline(&[r(0.0, 0.0, 1000.0, 200.0), r(400.0, -500.0, 600.0, 900.0)], &|_, _| false);
        assert!((total(&v) - (2400.0 + 3200.0)).abs() < 1.0);
    }

    #[test]
    fn texts_and_names_are_plain_ascii() {
        assert_eq!(plain("회의실 Ø50 24 m²"), "\\U+D68C\\U+C758\\U+C2E4 %%c50 24 m\\U+00B2");
        assert_eq!(symbol_name("Door 900×2100"), "DOOR_900_2100");
        assert_eq!((num(-0.00001), num(12.5), num(300.0)), ("0".into(), "12.5".into(), "300".into()));
    }

    /// The sample school goes out as DXF and comes back with the same quantities.
    #[test]
    fn an_exported_plan_reads_back_with_the_same_quantities() {
        let proj = crate::sample::sample_project();
        crate::parts::sync(&proj.parts);
        let joins = compute_joins(&proj);
        let out = plan(&proj, &joins, 0, "1F", 100.0, &|_| true);
        assert!(out.text.is_ascii());
        if let Some(dir) = std::env::var_os("PLANBOM_OUT") {
            std::fs::write(std::path::Path::new(&dir).join("school_1f.dxf"), &out.text).unwrap();
        }
        let back = crate::cad::load_bytes(out.text.as_bytes()).unwrap();
        assert_eq!(back.unit.mm, 1.0);
        let got = crate::examples::build_all(&back, "x.dxf");
        // lengths by type and size, to see where a difference comes from
        let mut by: BTreeMap<String, (f64, f64, usize, usize)> = BTreeMap::new();
        for (k, p) in [&proj, &got].into_iter().enumerate() {
            for e in p.elements.iter().filter(|e| e.level == 0 && e.ends().is_some()) {
                let sys = match &e.kind {
                    Kind::Duct { sys, .. } => format!("{sys:?}"),
                    Kind::Pipe { sys, .. } => format!("{sys:?}"),
                    _ => String::new(),
                };
                let q = by.entry(format!("{:?} {sys} {}", e.cat(), e.type_name())).or_default();
                if k == 0 {
                    q.0 += e.length() as f64 / 1000.0;
                    q.2 += 1;
                } else {
                    q.1 += e.length() as f64 / 1000.0;
                    q.3 += 1;
                }
            }
        }
        for (k, (a, b, n, m)) in &by {
            eprintln!("{} {k:<40} {n:>3} × {a:>8.2} m   back {m:>3} × {b:>8.2} m", if (a - b).abs() < 0.05 { "  " } else { "* " });
        }
        let want = crate::examples::Totals::of(&proj, Some(0));
        let got = crate::examples::Totals::of(&got, Some(0));
        eprintln!("want {want:?}\ngot  {got:?}");
        assert_eq!((got.doors, got.windows, got.columns), (want.doors, want.windows, want.columns));
        assert_eq!((got.terminals, got.sprinklers, got.lights, got.panels, got.equipment), (want.terminals, want.sprinklers, want.lights, want.panels, want.equipment));
        assert_eq!(got.rooms, want.rooms);
        let near = |a: f64, b: f64, part: f64| (a - b).abs() <= b.abs() * part;
        assert!(near(got.wall_m, want.wall_m, 0.005), "wall {} {}", got.wall_m, want.wall_m);
        assert!(near(got.room_m2, want.room_m2, 0.005), "rooms {} {}", got.room_m2, want.room_m2);
        assert!(near(got.pipe_m, want.pipe_m, 0.005), "pipes {} {}", got.pipe_m, want.pipe_m);
        assert!(near(got.tray_m, want.tray_m, 0.01), "tray {} {}", got.tray_m, want.tray_m);
        assert!(near(got.duct_m2, want.duct_m2, 0.03), "duct {} {}", got.duct_m2, want.duct_m2);
    }

    #[test]
    fn dxf_exports_duct_sheet_metal_layer() {
        let mut proj = Project::blank();
        let id = proj.new_id();
        proj.elements.push(Element {
            id,
            level: 0,
            kind: Kind::Duct { a: p2(0.0, 0.0), b: p2(5000.0, 0.0), w: 600.0, h: 400.0, z: 2800.0, sys: DuctSys::Supply },
            mark: "D1".into(),
            note: String::new(),
        });
        let joins = Joins::default();
        let p = plan(&proj, &joins, 0, "Sheet Test", 100.0, &|_| true);
        assert!(p.text.contains("M-DUCT-SHEET"), "expected M-DUCT-SHEET layer in DXF");
        assert!(p.text.contains("0.6T"), "expected 0.6T gauge label in DXF");
        assert!(p.text.contains("kg"), "expected kg weight label in DXF");
    }
}
