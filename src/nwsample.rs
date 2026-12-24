//! The example model of the library: a two-storey office put together from three files, the way
//! coordination models are. All its sizes are round numbers, so every quantity can be worked
//! out by hand (`examples::verify` does that).
//!
//! All sizes here are in mm; the file is in feet like the ones that come out of Revit.

use crate::nwd::write::{block, bytes, At, From, Nd, Nwd, Put, Shape, Tab, Val};
use std::collections::HashMap;

const FT: f64 = 304.8;
/// From floor to floor, and the walls in between
const STOREY: f32 = 4000.0;
const WALL_H: f32 = 3800.0;
const FILES: [(&str, &str); 3] = [("건축.nwc", "Architecture.nwc"), ("기계설비.nwc", "Mechanical.nwc"), ("전기소방.nwc", "Electrical-Fire.nwc")];

const WALL: [u8; 4] = [0xD6, 0xD0, 0xC4, 0xFF];
const INNER: [u8; 4] = [0xE8, 0xE4, 0xDA, 0xFF];
const CONCRETE: [u8; 4] = [0xBE, 0xBE, 0xBA, 0xFF];
const SLAB: [u8; 4] = [0xCE, 0xCC, 0xC4, 0xFF];
const WOOD: [u8; 4] = [0xA8, 0x7A, 0x4E, 0xFF];
const FRAME: [u8; 4] = [0xF2, 0xF2, 0xF0, 0xFF];
const GLASS: [u8; 4] = [0x9C, 0xC8, 0xE0, 0x80];
const STEEL: [u8; 4] = [0xB4, 0xB8, 0xBC, 0xFF];
const WHITE: [u8; 4] = [0xEC, 0xEC, 0xEA, 0xFF];
const MACHINE: [u8; 4] = [0x86, 0x96, 0xA4, 0xFF];
const RED: [u8; 4] = [0xC8, 0x2C, 0x28, 0xFF];
const LAMP: [u8; 4] = [0xF6, 0xEC, 0xB4, 0xFF];
const CABINET: [u8; 4] = [0x9A, 0x9E, 0x92, 0xFF];

type P3 = [f32; 3];

/// One element of the model.
struct El {
    level: usize,
    cat: String,
    family: String,
    typ: String,
    id: i32,
    /// Family instances have their shape one line deeper
    instance: bool,
    hidden: bool,
    props: Vec<(String, &'static str, Val)>,
    puts: Vec<Put>,
}

struct Maker {
    en: bool,
    shapes: Vec<Shape>,
    /// Shapes there are already, by what they look like
    known: HashMap<String, usize>,
    files: [Vec<El>; 3],
    id: i32,
}

fn ft(p: P3) -> [f64; 3] {
    p.map(|v| v as f64 / FT)
}

fn small(p: P3) -> P3 {
    p.map(|v| (v as f64 / FT) as f32)
}

/// Something flat with rectangular holes, as one closed body: `u` × `v` large and `t` thick.
/// `at` tells where a point of it lies; it must not mirror.
fn plate(u: (f32, f32), v: (f32, f32), t: f32, holes: &[[f32; 4]], at: impl Fn(f32, f32, f32) -> P3) -> Shape {
    let cuts = |a: (f32, f32), i: usize| {
        let mut c: Vec<f32> = holes.iter().flat_map(|h| [h[i], h[i + 2]]).chain([a.0, a.1]).map(|x| x.clamp(a.0, a.1)).collect();
        c.sort_by(f32::total_cmp);
        c.dedup();
        c
    };
    let (us, vs) = (cuts(u, 0), cuts(v, 1));
    let (nu, nv) = (us.len() - 1, vs.len() - 1);
    let full = |i: isize, j: isize| {
        if i < 0 || j < 0 || i >= nu as isize || j >= nv as isize {
            return false;
        }
        let (x, y) = ((us[i as usize] + us[i as usize + 1]) * 0.5, (vs[j as usize] + vs[j as usize + 1]) * 0.5);
        !holes.iter().any(|h| x > h[0] && x < h[2] && y > h[1] && y < h[3])
    };
    let mut pts = vec![];
    for z in [0.0, t] {
        for y in &vs {
            for x in &us {
                pts.push(small(at(*x, *y, z)));
            }
        }
    }
    let n = |i: usize, j: usize, k: usize| k * us.len() * vs.len() + j * us.len() + i;
    let mut faces = vec![];
    for j in 0..nv {
        for i in 0..nu {
            let (a, b) = (i as isize, j as isize);
            if !full(a, b) {
                continue;
            }
            faces.push(vec![n(i, j, 1), n(i + 1, j, 1), n(i + 1, j + 1, 1), n(i, j + 1, 1)]);
            faces.push(vec![n(i, j, 0), n(i, j + 1, 0), n(i + 1, j + 1, 0), n(i + 1, j, 0)]);
            // the edge, where nothing follows
            if !full(a, b - 1) {
                faces.push(vec![n(i, j, 0), n(i + 1, j, 0), n(i + 1, j, 1), n(i, j, 1)]);
            }
            if !full(a, b + 1) {
                faces.push(vec![n(i + 1, j + 1, 0), n(i, j + 1, 0), n(i, j + 1, 1), n(i + 1, j + 1, 1)]);
            }
            if !full(a - 1, b) {
                faces.push(vec![n(i, j + 1, 0), n(i, j, 0), n(i, j, 1), n(i, j + 1, 1)]);
            }
            if !full(a + 1, b) {
                faces.push(vec![n(i + 1, j, 0), n(i + 1, j + 1, 0), n(i + 1, j + 1, 1), n(i + 1, j, 1)]);
            }
        }
    }
    Shape::Solid(pts, faces)
}

impl Maker {
    fn t(&self, ko: &str, en: &str) -> String {
        if self.en { en } else { ko }.to_string()
    }

    fn shape(&mut self, key: String, make: impl FnOnce() -> Shape) -> usize {
        if let Some(i) = self.known.get(&key) {
            return *i;
        }
        self.shapes.push(make());
        self.known.insert(key, self.shapes.len() - 1);
        self.shapes.len() - 1
    }

    /// Blocks between two corners; those of the same size share their shape.
    fn blocks(&mut self, list: &[(P3, P3)], rgba: [u8; 4]) -> Vec<Put> {
        list.iter()
            .map(|(lo, hi)| {
                let s = [hi[0] - lo[0], hi[1] - lo[1], hi[2] - lo[2]];
                let shape = self.shape(format!("block {s:?}"), || block([0.0; 3], small(s)));
                Put { shape, at: At::Move(ft(*lo)), rgba }
            })
            .collect()
    }

    /// A pipe along one of the axes, made along x and turned.
    fn tube(&mut self, a: P3, b: P3, dia: f32, rgba: [u8; 4]) -> Vec<Put> {
        let d = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
        let l = d[0].abs() + d[1].abs() + d[2].abs();
        let (l, r) = (small([l, 0.0, 0.0])[0], small([dia * 0.5, 0.0, 0.0])[0]);
        let from = [a[0].min(b[0]), a[1].min(b[1]), a[2].min(b[2])];
        let h = std::f64::consts::FRAC_1_SQRT_2;
        let turn = if d[0] != 0.0 {
            [0.0, 0.0, 0.0, 1.0]
        } else if d[1] != 0.0 {
            [0.0, 0.0, h, h]
        } else {
            [0.0, -h, 0.0, h]
        };
        let end = [l, 0.0, 0.0];
        let parts = [
            self.shape(format!("side {l} {r}"), || Shape::Side { a: [0.0; 3], b: end, r }),
            self.shape(format!("disc 0 {r}"), || Shape::Disc { c: [0.0; 3], up: [-1.0, 0.0, 0.0], r }),
            self.shape(format!("disc {l} {r}"), || Shape::Disc { c: end, up: [1.0, 0.0, 0.0], r }),
        ];
        parts.map(|shape| Put { shape, at: if d[0] != 0.0 { At::Move(ft(from)) } else { At::Turn(ft(from), turn) }, rgba }).to_vec()
    }

    fn el(&mut self, file: usize, level: usize, cat: (&str, &str), family: (&str, &str), typ: (&str, &str), puts: Vec<Put>) -> &mut El {
        self.id += 1;
        let e = El {
            level,
            cat: self.t(cat.0, cat.1),
            family: self.t(family.0, family.1),
            typ: self.t(typ.0, typ.1),
            id: 300_000 + self.id,
            instance: false,
            hidden: false,
            props: vec![],
            puts,
        };
        self.files[file].push(e);
        let i = self.files[file].len() - 1;
        &mut self.files[file][i]
    }

    /// A wall along x or y with holes given as [from, height, to, height] along it.
    fn wall(&mut self, level: usize, a: (f32, f32), b: (f32, f32), thick: f32, holes: &[[f32; 4]]) {
        let z = level as f32 * STOREY;
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let l = dx + dy;
        let s = if dx > 0.0 {
            plate((0.0, l), (0.0, WALL_H), thick, holes, |u, v, w| [a.0 + u, a.1 + thick * 0.5 - w, z + v])
        } else {
            plate((0.0, l), (0.0, WALL_H), thick, holes, |u, v, w| [a.0 - thick * 0.5 + w, a.1 + u, z + v])
        };
        self.shapes.push(s);
        let outer = thick >= 300.0;
        let put = Put { shape: self.shapes.len() - 1, at: At::Free([0.0; 3]), rgba: if outer { WALL } else { INNER } };
        let area = l * WALL_H - holes.iter().map(|h| (h[2] - h[0]) * (h[3] - h[1])).sum::<f32>();
        let typ = if outer { ("외벽 300", "Exterior 300") } else { ("내벽 150", "Partition 150") };
        let (nl, na, nv) = (self.t("길이", "Length"), self.t("면적", "Area"), self.t("볼륨", "Volume"));
        let e = self.el(0, level, ("벽", "Walls"), ("기본 벽", "Basic Wall"), typ, vec![put]);
        e.props.push((nl, LENGTH, Val::Len(l as f64 / FT)));
        e.props.push((na, "lcldrevit_parameter_-1012805", Val::Area(area as f64 / FT / FT)));
        e.props.push((nv, "lcldrevit_parameter_-1012806", Val::Vol(area as f64 * thick as f64 / FT / FT / FT)));
    }

    fn slab(&mut self, level: usize, holes: &[[f32; 4]], roof: bool) {
        let z = level as f32 * STOREY;
        self.shapes.push(plate((-150.0, 24_150.0), (-150.0, 12_150.0), 200.0, holes, |u, v, w| [u, v, z - 200.0 + w]));
        let put = Put { shape: self.shapes.len() - 1, at: At::Free([0.0; 3]), rgba: SLAB };
        let area = 24_300.0 * 12_300.0 - holes.iter().map(|h| (h[2] - h[0]) * (h[3] - h[1])).sum::<f32>();
        let (cat, family) = if roof { (("지붕", "Roofs"), ("기본 지붕", "Basic Roof")) } else { (("바닥", "Floors"), ("바닥", "Floor")) };
        let (na, nv) = (self.t("면적", "Area"), self.t("볼륨", "Volume"));
        let e = self.el(0, level, cat, family, ("콘크리트 200", "Concrete 200"), vec![put]);
        // the roof is off in the file, as people leave it to look inside
        e.hidden = roof;
        e.props.push((na, "lcldrevit_parameter_-1012805", Val::Area(area as f64 / FT / FT)));
        e.props.push((nv, "lcldrevit_parameter_-1012806", Val::Vol(area as f64 * 200.0 / FT / FT / FT)));
    }

    /// Lengths of a duct, a pipe or a tray, its size and its system.
    fn run(&mut self, file: usize, level: usize, what: Run, a: P3, b: P3, puts: Vec<Put>, size: String, system: (&str, &str)) {
        let l = (b[0] - a[0]).abs() + (b[1] - a[1]).abs() + (b[2] - a[2]).abs();
        let (cat, family, typ, key) = match what {
            Run::Duct(false) => (("덕트", "Ducts"), ("직사각형 덕트", "Rectangular Duct"), ("엘보 / 티", "Elbows / Tees"), DUCT_SYSTEM),
            Run::Duct(true) => (("덕트", "Ducts"), ("원형 덕트", "Round Duct"), ("탭", "Taps"), DUCT_SYSTEM),
            Run::Pipe(typ) => (("배관", "Pipes"), ("배관 유형", "Pipe Types"), typ, "lcldrevit_parameter_-1140334"),
            Run::Tray => (("케이블 트레이", "Cable Trays"), ("케이블 트레이 (피팅 포함)", "Cable Tray with Fittings"), ("펀칭형", "Perforated"), ""),
        };
        let (nl, ns, na, ny) = (self.t("길이", "Length"), self.t("크기", "Size"), self.t("면적", "Area"), self.t("시스템 유형", "System Type"));
        let sys = self.t(system.0, system.1);
        let e = self.el(file, level, cat, family, typ, puts);
        e.props.push((nl, LENGTH, Val::Len(l as f64 / FT)));
        if let Run::Duct(round) = what {
            let d: Vec<f64> = size.trim_end_matches('ø').split('x').filter_map(|v| v.parse().ok()).collect();
            let around = if round { std::f64::consts::PI * d[0] } else { 2.0 * (d[0] + d[1]) };
            e.props.push((na, "lcldrevit_parameter_-1114120", Val::Area(around * l as f64 / FT / FT)));
        }
        e.props.push((ns, "lcldrevit_parameter_-1114240", Val::Text(size)));
        if !key.is_empty() {
            e.props.push((ny, key, Val::Text(format!("SystemType \"{sys}\", #540001"))));
        }
    }

    /// A rectangular duct; `w` lies across, `h` stands. A riser has `w` along x.
    fn duct(&mut self, level: usize, a: P3, b: P3, w: f32, h: f32, sys: (&str, &str)) {
        let (lo, hi) = around(a, b, w, h);
        let puts = self.blocks(&[(lo, hi)], STEEL);
        self.run(1, level, Run::Duct(false), a, b, puts, format!("{w}x{h}"), sys);
    }

    fn round(&mut self, level: usize, a: P3, b: P3, dia: f32, sys: (&str, &str)) {
        let puts = self.tube(a, b, dia, STEEL);
        self.run(1, level, Run::Duct(true), a, b, puts, format!("{dia}ø"), sys);
    }

    fn pipe(&mut self, file: usize, level: usize, a: P3, b: P3, dia: f32, typ: (&'static str, &'static str), sys: (&str, &str)) {
        // steel pipes are named after what is inside
        let out = dia * 1.14;
        let puts = self.tube(a, b, out, if file == 2 { RED } else { STEEL });
        self.run(file, level, Run::Pipe(typ), a, b, puts, format!("{dia}ø"), sys);
    }

    /// Something of a family: placed, with a type and a mark.
    fn thing(&mut self, file: usize, level: usize, cat: (&str, &str), family: (&str, &str), typ: (&str, &str), puts: Vec<Put>) -> &mut El {
        let e = self.el(file, level, cat, family, typ, puts);
        e.instance = true;
        e
    }

    fn fitting(&mut self, level: usize, at: P3, size: P3, tee: bool, text: &str, sys: (&str, &str)) {
        let h = size.map(|v| v * 0.5);
        let puts = self.blocks(&[([at[0] - h[0], at[1] - h[1], at[2] - h[2]], [at[0] + h[0], at[1] + h[1], at[2] + h[2]])], STEEL);
        let (ns, ny) = (self.t("크기", "Size"), self.t("시스템 유형", "System Type"));
        let sys = self.t(sys.0, sys.1);
        let family = if tee { ("직사각형 티", "Rectangular Tee") } else { ("직사각형 엘보 - 베인", "Rectangular Elbow - Vanes") };
        let e = self.thing(1, level, ("덕트 피팅", "Duct Fittings"), family, ("표준", "Standard"), puts);
        e.props.push((ns, "lcldrevit_parameter_-1114240", Val::Text(text.into())));
        e.props.push((ny, DUCT_SYSTEM, Val::Text(format!("SystemType \"{sys}\", #540001"))));
    }

    fn terminal(&mut self, level: usize, x: f32, y: f32, grille: bool, flow: u32) {
        let z = level as f32 * STOREY + 2700.0;
        let face = if grille { 250.0 } else { 300.0 };
        let mut puts = self.blocks(&[([x - face, y - face, z], [x + face, y + face, z + 40.0])], WHITE);
        if grille {
            puts.extend(self.blocks(&[([x - 200.0, y - 200.0, z + 40.0], [x + 200.0, y + 200.0, z + 50.0])], STEEL));
        } else {
            // the box the round duct ends in
            puts.extend(self.blocks(&[([x - 200.0, y - 200.0, z + 40.0], [x + 200.0, y + 200.0, z + 760.0])], STEEL));
        }
        let (ns, ny, nf) = (self.t("크기", "Size"), self.t("시스템 유형", "System Type"), self.t("흐름", "Flow"));
        let sys = if grille { self.t(RETURN.0, RETURN.1) } else { self.t(SUPPLY.0, SUPPLY.1) };
        let (family, typ) = if grille { (("환기 그릴", "Return Grille"), ("500 x 500", "500 x 500")) } else { (("급기 디퓨저", "Supply Diffuser"), ("600 x 600", "600 x 600")) };
        let e = self.thing(1, level, ("공기 터미널", "Air Terminals"), family, typ, puts);
        e.props.push((ns, "lcldrevit_parameter_-1114240", Val::Text(if grille { "500x500".into() } else { "250ø".into() })));
        e.props.push((ny, DUCT_SYSTEM, Val::Text(format!("SystemType \"{sys}\", #540001"))));
        e.props.push((nf, "lcldrevit_parameter_-1013405", Val::Text(format!("{flow} m³/h"))));
    }

    fn mark(&mut self, file: usize, text: &str) {
        let n = self.t("표식", "Mark");
        if let Some(e) = self.files[file].last_mut() {
            e.props.push((n, "lcldrevit_parameter_-1001203", Val::Text(text.into())));
        }
    }
}

const LENGTH: &str = "lcldrevit_parameter_-1004005";
const DUCT_SYSTEM: &str = "lcldrevit_parameter_-1140333";
const SUPPLY: (&str, &str) = ("급기", "Supply Air");
const RETURN: (&str, &str) = ("환기", "Return Air");

enum Run {
    /// Round or not
    Duct(bool),
    Pipe((&'static str, &'static str)),
    Tray,
}

/// The block around a line along one of the axes.
fn around(a: P3, b: P3, w: f32, h: f32) -> (P3, P3) {
    let (lo, hi) = ([0, 1, 2].map(|k| a[k].min(b[k])), [0, 1, 2].map(|k| a[k].max(b[k])));
    let e = if a[0] != b[0] {
        [0.0, w, h]
    } else if a[1] != b[1] {
        [w, 0.0, h]
    } else {
        [w, h, 0.0]
    }
    .map(|v| v * 0.5);
    ([lo[0] - e[0], lo[1] - e[1], lo[2] - e[2]], [hi[0] + e[0], hi[1] + e[1], hi[2] + e[2]])
}

/// Middle of the three rooms on either side of the corridor
const ROOMS: [f32; 3] = [4000.0, 12_000.0, 20_000.0];

fn building(m: &mut Maker) {
    for (i, x) in [0.0, 8000.0, 16_000.0, 24_000.0].into_iter().enumerate() {
        grid(m, [x, -2500.0], [x, 14_500.0], &(i + 1).to_string());
    }
    for (i, y) in [0.0, 12_000.0].into_iter().enumerate() {
        grid(m, [-2500.0, y], [26_500.0, y], ["A", "B"][i]);
    }
    // where risers pass the upper floor
    let holes = [[22_550.0, 6050.0, 23_450.0, 6750.0], [19_250.0, 5200.0, 20_050.0, 5800.0], [350.0, 5250.0, 650.0, 5550.0], [23_150.0, 10_250.0, 23_450.0, 10_550.0], [23_150.0, 9450.0, 23_450.0, 9750.0]];
    m.slab(0, &[], false);
    m.slab(1, &holes, false);
    m.slab(2, &[], true);
    for l in 0..2 {
        let z = l as f32 * STOREY;
        let window = |x: f32| [x - 1500.0, 900.0, x + 1500.0, 2500.0];
        // the long walls close the corners
        let long: Vec<[f32; 4]> = ROOMS.iter().map(|x| window(x + 150.0)).collect();
        m.wall(l, (-150.0, 0.0), (24_150.0, 0.0), 300.0, &long);
        m.wall(l, (-150.0, 12_000.0), (24_150.0, 12_000.0), 300.0, &long);
        let entrance = [[4950.0, 0.0, 6750.0, 2100.0]];
        m.wall(l, (0.0, 150.0), (0.0, 11_850.0), 300.0, if l == 0 { &entrance } else { &[] });
        m.wall(l, (24_000.0, 150.0), (24_000.0, 11_850.0), 300.0, &[]);
        // a corridor between two rows of three rooms, a door to each
        let doors: Vec<[f32; 4]> = ROOMS.iter().map(|x| [x + 1950.0 - 150.0, 0.0, x + 2850.0 - 150.0, 2100.0]).collect();
        for y in [5000.0, 7000.0] {
            m.wall(l, (150.0, y), (23_850.0, y), 150.0, &doors);
        }
        for x in [8000.0, 16_000.0] {
            m.wall(l, (x, 150.0), (x, 4925.0), 150.0, &[]);
            m.wall(l, (x, 7075.0), (x, 11_850.0), 150.0, &[]);
        }
        let mut n = 100 * (l + 1);
        for y in [5000.0, 7000.0] {
            for x in ROOMS {
                n += 1;
                let leaf = ([x + 1990.0, y - 20.0, z], [x + 2810.0, y + 20.0, z + 2060.0]);
                let sides = [([x + 1950.0, y - 75.0, z], [x + 1990.0, y + 75.0, z + 2100.0]), ([x + 2810.0, y - 75.0, z], [x + 2850.0, y + 75.0, z + 2100.0]), ([x + 1990.0, y - 75.0, z + 2060.0], [x + 2810.0, y + 75.0, z + 2100.0])];
                let mut puts = m.blocks(&sides, FRAME);
                puts.extend(m.blocks(&[leaf], WOOD));
                m.thing(0, l, ("문", "Doors"), ("외여닫이", "Single-Flush"), ("900 x 2100", "900 x 2100"), puts);
                m.mark(0, &n.to_string());
            }
        }
        if l == 0 {
            let puts = m.blocks(&[([-20.0, 5100.0, 0.0], [20.0, 5995.0, 2100.0]), ([-20.0, 6005.0, 0.0], [20.0, 6900.0, 2100.0])], WOOD);
            m.thing(0, l, ("문", "Doors"), ("양여닫이", "Double-Flush"), ("1800 x 2100", "1800 x 2100"), puts);
            m.mark(0, "100");
        }
        for y in [0.0, 12_000.0] {
            for x in ROOMS {
                let (x0, x1, z0, z1) = (x - 1500.0, x + 1500.0, z + 900.0, z + 2500.0);
                let bar = |a: f32, b: f32, c: f32, d: f32| ([a, y - 40.0, c], [b, y + 40.0, d]);
                let mut puts = m.blocks(&[bar(x0, x1, z0, z0 + 50.0), bar(x0, x1, z1 - 50.0, z1), bar(x0, x0 + 50.0, z0 + 50.0, z1 - 50.0), bar(x1 - 50.0, x1, z0 + 50.0, z1 - 50.0), bar(x - 25.0, x + 25.0, z0 + 50.0, z1 - 50.0)], FRAME);
                puts.extend(m.blocks(&[([x0 + 50.0, y - 6.0, z0 + 50.0], [x - 25.0, y + 6.0, z1 - 50.0]), ([x + 25.0, y - 6.0, z0 + 50.0], [x1 - 50.0, y + 6.0, z1 - 50.0])], GLASS));
                m.thing(0, l, ("창", "Windows"), ("미닫이창", "Sliding"), ("3000 x 1600", "3000 x 1600"), puts);
            }
        }
        for x in [0.0, 8000.0, 16_000.0, 24_000.0] {
            for y in [0.0, 12_000.0] {
                let puts = m.blocks(&[([x - 250.0, y - 250.0, z], [x + 250.0, y + 250.0, z + WALL_H])], CONCRETE);
                let n = m.t("볼륨", "Volume");
                let e = m.thing(0, l, ("구조 기둥", "Structural Columns"), ("콘크리트-사각형-기둥", "Concrete-Rectangular-Column"), ("500 x 500", "500 x 500"), puts);
                e.props.push((n, "lcldrevit_parameter_-1012806", Val::Vol(0.25 * 3.8 * 1.0e9 / FT / FT / FT)));
            }
        }
    }
}

fn grid(m: &mut Maker, a: [f32; 2], b: [f32; 2], name: &str) {
    m.shapes.push(Shape::Lines(vec![vec![small([a[0], a[1], 0.0]), small([b[0], b[1], 0.0])]], [0x70, 0x70, 0x70, 0xFF]));
    let put = Put { shape: m.shapes.len() - 1, at: At::Free([0.0; 3]), rgba: [0x70, 0x70, 0x70, 0xFF] };
    m.el(0, 0, ("그리드", "Grids"), ("그리드", "Grid"), (name, name), vec![put]);
}

fn services(m: &mut Maker) {
    // the air handling unit in the room at the back, its supply duct on top and to the corridor
    let puts = {
        let mut p = m.blocks(&[([18_200.0, 9100.0, 100.0], [21_800.0, 10_900.0, 1800.0])], MACHINE);
        p.extend(m.blocks(&[([18_200.0, 9150.0, 0.0], [21_800.0, 9250.0, 100.0]), ([18_200.0, 10_750.0, 0.0], [21_800.0, 10_850.0, 100.0])], CABINET));
        p.extend(m.blocks(&[([18_900.0, 9080.0, 300.0], [19_700.0, 9100.0, 1600.0]), ([20_300.0, 9080.0, 300.0], [21_100.0, 9100.0, 1600.0])], STEEL));
        p
    };
    m.thing(1, 0, ("기계 장비", "Mechanical Equipment"), ("공조기 (AHU)", "Air Handling Unit"), ("10,000 CMH", "10,000 CMH"), puts);
    m.mark(1, "AHU-1");
    for (i, y) in [10_400.0f32, 9600.0].into_iter().enumerate() {
        let mut p = m.blocks(&[([22_300.0, y - 150.0, 400.0], [22_800.0, y + 150.0, 800.0])], MACHINE);
        p.extend(m.tube([22_550.0, y, 800.0], [22_550.0, y, 1100.0], 220.0, CABINET));
        m.thing(1, 0, ("기계 장비", "Mechanical Equipment"), ("인라인 펌프", "Inline Pump"), ("50A", "50A"), p);
        m.mark(1, ["P-1", "P-2"][i]);
    }
    let big = "800x400-800x400";
    m.duct(0, [18_800.0, 10_000.0, 1800.0], [18_800.0, 10_000.0, 3100.0], 800.0, 400.0, SUPPLY);
    m.fitting(0, [18_800.0, 10_000.0, 3300.0], [800.0, 800.0, 400.0], false, big, SUPPLY);
    m.duct(0, [18_400.0, 10_000.0, 3300.0], [17_400.0, 10_000.0, 3300.0], 800.0, 400.0, SUPPLY);
    m.fitting(0, [17_000.0, 10_000.0, 3300.0], [800.0, 800.0, 400.0], false, big, SUPPLY);
    m.duct(0, [17_000.0, 9600.0, 3300.0], [17_000.0, 6800.0, 3300.0], 800.0, 400.0, SUPPLY);
    m.fitting(0, [17_000.0, 6400.0, 3300.0], [800.0, 800.0, 400.0], true, "800x400-600x400-800x400", SUPPLY);
    m.duct(0, [16_600.0, 6400.0, 3300.0], [1400.0, 6400.0, 3300.0], 800.0, 400.0, SUPPLY);
    // on to the upper floor
    let mid = "600x400-600x400";
    m.duct(0, [17_400.0, 6400.0, 3300.0], [22_600.0, 6400.0, 3300.0], 600.0, 400.0, SUPPLY);
    m.fitting(0, [23_000.0, 6400.0, 3300.0], [800.0, 600.0, 400.0], false, mid, SUPPLY);
    m.duct(0, [23_000.0, 6400.0, 3500.0], [23_000.0, 6400.0, 7100.0], 600.0, 400.0, SUPPLY);
    m.fitting(1, [23_000.0, 6400.0, 7300.0], [800.0, 600.0, 400.0], false, mid, SUPPLY);
    m.duct(1, [22_600.0, 6400.0, 7300.0], [1400.0, 6400.0, 7300.0], 600.0, 400.0, SUPPLY);
    for l in 0..2 {
        let z = l as f32 * STOREY + 3300.0;
        // the duct is 800 or 600 wide
        let half = [400.0, 300.0][l];
        for x in ROOMS {
            m.round(l, [x, 6400.0 - half, z], [x, 2700.0, z], 250.0, SUPPLY);
            m.terminal(l, x, 2500.0, false, 900);
            // the room of the air handling unit has none
            if l == 1 || x < 16_000.0 {
                m.round(l, [x, 6400.0 + half, z], [x, 9300.0, z], 250.0, SUPPLY);
                m.terminal(l, x, 9500.0, false, 900);
            }
        }
        for x in [4000.0, 10_000.0, 15_000.0] {
            m.terminal(l, x, 5500.0, true, 1600);
        }
    }
    // and back
    let back = "500x300-500x300";
    m.duct(0, [1400.0, 5500.0, 2900.0], [19_400.0, 5500.0, 2900.0], 500.0, 300.0, RETURN);
    m.fitting(0, [19_650.0, 5500.0, 2900.0], [500.0, 500.0, 300.0], true, "500x300-500x300-500x300", RETURN);
    m.duct(0, [19_650.0, 5750.0, 2900.0], [19_650.0, 9650.0, 2900.0], 500.0, 300.0, RETURN);
    m.fitting(0, [19_650.0, 9900.0, 2900.0], [500.0, 500.0, 300.0], false, back, RETURN);
    m.duct(0, [19_650.0, 9900.0, 1800.0], [19_650.0, 9900.0, 2750.0], 500.0, 300.0, RETURN);
    m.duct(1, [1400.0, 5500.0, 6900.0], [19_400.0, 5500.0, 6900.0], 500.0, 300.0, RETURN);
    m.fitting(1, [19_650.0, 5500.0, 6900.0], [500.0, 500.0, 300.0], false, back, RETURN);
    m.duct(0, [19_650.0, 5500.0, 3050.0], [19_650.0, 5500.0, 6750.0], 500.0, 300.0, RETURN);
    // chilled water from the roof
    let steel = ("강관 - 배관용", "Steel - Standard");
    for (y, sys) in [(10_400.0, ("냉수 공급", "Chilled Water Supply")), (9600.0, ("냉수 환수", "Chilled Water Return"))] {
        m.pipe(1, 0, [21_800.0, y, 600.0], [23_300.0, y, 600.0], 50.0, steel, sys);
        m.pipe(1, 0, [23_300.0, y, 600.0], [23_300.0, y, 7800.0], 50.0, steel, sys);
    }
    m.pipe(1, 0, [18_200.0, 9500.0, 100.0], [16_400.0, 9500.0, 100.0], 25.0, ("PVC", "PVC"), ("응축수 배수", "Condensate Drain"));
}

fn power_and_fire(m: &mut Maker) {
    let steel = ("소화배관 - 백관", "Fire - Galvanized");
    let fire = ("소화", "Fire Protection Wet");
    m.pipe(2, 0, [500.0, 5400.0, 0.0], [500.0, 5400.0, 7700.0], 100.0, steel, fire);
    for l in 0..2 {
        let z = l as f32 * STOREY;
        m.pipe(2, l, [500.0, 5400.0, z + 3700.0], [23_500.0, 5400.0, z + 3700.0], 100.0, steel, fire);
        for x in ROOMS {
            for dx in [-2000.0, 2000.0] {
                for y in [2500.0, 9500.0] {
                    let x = x + dx;
                    m.pipe(2, l, [x, 5400.0, z + 3700.0], [x, y, z + 3700.0], 25.0, steel, fire);
                    m.pipe(2, l, [x, y, z + 2750.0], [x, y, z + 3700.0], 25.0, steel, fire);
                    let mut p = m.tube([x, y, z + 2715.0], [x, y, z + 2750.0], 40.0, RED);
                    p.extend(m.tube([x, y, z + 2700.0], [x, y, z + 2704.0], 70.0, WHITE));
                    m.thing(2, l, ("스프링클러", "Sprinklers"), ("하향식 헤드", "Pendent Head"), ("15A 72°C", "15A 72°C"), p);
                }
            }
        }
        // a tray above the supply duct
        let (a, b) = ([1000.0, 6400.0, z + 3600.0], [22_000.0, 6400.0, z + 3600.0]);
        let p = m.blocks(&[([1000.0, 6250.0, z + 3550.0], [22_000.0, 6550.0, z + 3553.0]), ([1000.0, 6250.0, z + 3553.0], [22_000.0, 6253.0, z + 3650.0]), ([1000.0, 6547.0, z + 3553.0], [22_000.0, 6550.0, z + 3650.0])], STEEL);
        m.run(2, l, Run::Tray, a, b, p, "300x100".into(), ("", ""));
        let p = m.blocks(&[([23_600.0, 5150.0, z + 200.0], [23_850.0, 5950.0, z + 2000.0])], CABINET);
        m.thing(2, l, ("전기 시설물", "Electrical Equipment"), ("분전반", "Panelboard"), ("208V", "208V"), p);
        m.mark(2, ["LP-1", "LP-2"][l]);
        let lamp = |m: &mut Maker, x: f32, y: f32| {
            let p = m.blocks(&[([x - 600.0, y - 150.0, z + 2700.0], [x + 600.0, y + 150.0, z + 2780.0])], LAMP);
            m.thing(2, l, ("조명 설비", "Lighting Fixtures"), ("LED 면조명", "LED Panel"), ("1200 x 300 40W", "1200 x 300 40W"), p);
        };
        for x in ROOMS {
            for y in [1300.0, 10_900.0] {
                for dx in [-1300.0, 1300.0] {
                    lamp(m, x + dx, y);
                }
            }
            lamp(m, x, 6000.0);
        }
    }
}

/// The lines of the tree for one file: level, category, family, type and the elements.
fn tree(m: &Maker, file: usize, elem: &mut i32) -> Vec<Nd> {
    let names = [m.t("1층", "Level 1"), m.t("2층", "Level 2"), m.t("지붕층", "Roof")];
    let words = [m.t("이름", "Name"), m.t("유형", "Type"), m.t("패밀리", "Family"), m.t("카테고리", "Category"), m.t("레벨", "Level"), m.t("고도", "Elevation")];
    let layer = (m.t("레이어", "Layer"), "LcRevitLayer".to_string());
    let sorted = (m.t("컬렉션", "Collection"), "LcRevitCollection".to_string());
    let shape = (m.t("복합 객체", "Composite Object"), "LcRevitComposite".to_string());
    let placed = (m.t("인서트 형상", "Insert Geometry"), "LcRevitInstance".to_string());
    fn inside<'a>(kids: &'a mut Vec<Nd>, name: &str, kind: &(String, String), flags: i32) -> &'a mut Vec<Nd> {
        let i = kids.iter().position(|k| k.name == name).unwrap_or_else(|| {
            kids.push(Nd { name: name.into(), kind: kind.clone(), flags, group: true, ..Default::default() });
            kids.len() - 1
        });
        &mut kids[i].kids
    }
    let mut top = vec![];
    for e in &m.files[file] {
        *elem += 1;
        let mut props = vec![
            (words[0].clone(), "LcRevitPropertyElementName", Val::Text(e.typ.clone())),
            (words[1].clone(), "LcRevitPropertyElementType", Val::Text(e.typ.clone())),
            (words[2].clone(), "LcRevitPropertyElementFamily", Val::Text(e.family.clone())),
            (words[3].clone(), "LcRevitPropertyElementCategory", Val::Text(e.cat.clone())),
            ("Id".to_string(), "LcRevitPropertyElementId", Val::Int(e.id)),
            (words[4].clone(), if e.instance { "lcldrevit_parameter_-1001352" } else { "lcldrevit_parameter_-1114000" }, Val::Text(format!("{} \"{}\", #{}", words[4], names[e.level], 311 + e.level))),
        ];
        props.extend(e.props.iter().cloned());
        let level = vec![(words[0].clone(), "LcRevitPropertyElementName", Val::Text(names[e.level].clone())), (words[5].clone(), "lcldrevit_parameter_-1007102", Val::Len(e.level as f64 * STOREY as f64 / FT))];
        let mut n = Nd {
            name: if e.family == e.typ { e.typ.clone() } else { format!("{} [{}]", e.typ, e.id) },
            kind: if e.instance { placed.clone() } else { shape.clone() },
            flags: if e.instance { 0x4_0000 } else { 0 } | e.hidden as i32,
            elem: *elem,
            tabs: vec![
                Tab { name: m.t("요소", "Element"), internal: "LcRevitData_Element", props, share: None },
                Tab { name: words[4].clone(), internal: "LcRevitData_Parameter", props: level, share: Some((file * 10 + e.level) as u32) },
            ],
            ..Default::default()
        };
        if e.instance {
            n.kids = vec![Nd { name: e.typ.clone(), kind: shape.clone(), puts: e.puts.clone(), ..Default::default() }];
        } else {
            n.puts = e.puts.clone();
        }
        let k = inside(&mut top, &names[e.level], &layer, 0x8_0000);
        let k = inside(k, &e.cat, &sorted, 0xC_0000);
        let k = inside(k, &e.family, &sorted, 0xC_0000);
        inside(k, &e.typ, &sorted, 0xC_0000).push(n);
    }
    top
}

/// The model as a file, in Korean or English.
pub fn coordination(en: bool) -> Vec<u8> {
    coordination_at(en, [0.0; 3], false)
}

/// The model as Revit writes it in survey coordinates: every shape lies `by` (mm) away, but the
/// levels keep the heights they have in Revit, from the project's own base point. `stray` puts
/// a marker 3 km away from the building, as real models sometimes have one.
pub fn coordination_at(en: bool, by: [f64; 3], stray: bool) -> Vec<u8> {
    let mut m = Maker { en, shapes: vec![], known: HashMap::new(), files: Default::default(), id: 0 };
    building(&mut m);
    services(&mut m);
    power_and_fire(&mut m);
    if stray {
        let p = m.blocks(&[([2_500_000.0, -1_800_000.0, 0.0], [2_501_000.0, -1_799_000.0, 1000.0])], CONCRETE);
        m.thing(0, 0, ("일반 모델", "Generic Models"), ("표지", "Marker"), ("1000", "1000"), p);
    }
    if by != [0.0; 3] {
        let add = |t: [f64; 3]| [0, 1, 2].map(|k| t[k] + by[k] / FT);
        for p in m.files.iter_mut().flatten().flat_map(|e| e.puts.iter_mut()) {
            p.at = match p.at {
                // the shape has its place in its points: it gets a placement of its own
                At::Free(t) | At::Move(t) => At::Move(add(t)),
                At::Turn(t, q) => At::Turn(add(t), q),
                At::Size(t, q, s) => At::Size(add(t), q, s),
                At::Any(a, t) => At::Any(a, add(t)),
            };
        }
    }
    let mut elem = 0;
    let loader = "nwexportrevit".to_string();
    let top = (0..3)
        .map(|i| {
            let name = m.t(FILES[i].0, FILES[i].1);
            Nd {
                name: name.clone(),
                kind: (m.t("파일", "File"), "LcOaPartition".into()),
                kids: tree(&m, i, &mut elem),
                from: Some(From { path: name.replace(".nwc", ".rvt"), loader: loader.clone(), unit: 3, lights: 0, short: false }),
                group: true,
                ..Default::default()
            }
        })
        .collect();
    bytes(&Nwd { top, shapes: m.shapes, from: From { path: "coordination.nwd".into(), loader, unit: 3, ..Default::default() }, version: 448, bits: 8, plain: false })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nwlink::{Kind, Loaded};

    #[test]
    fn the_example_is_whole() {
        for en in [false, true] {
            let d = coordination(en);
            assert!(d.len() < 200_000, "{} bytes", d.len());
            let f = Loaded::read(&d).unwrap();
            assert!(f.m.warns.is_empty(), "{:?}", f.m.warns);
            assert!(f.info.revit);
            assert_eq!((f.m.version, f.m.unit_mm), (448, Some(304.8)));
            assert_eq!(f.m.sources.len(), 3);
            let levels: Vec<i64> = f.info.levels.iter().map(|l| l.1.round() as i64).collect();
            assert_eq!(levels, [0, 4000, 8000]);
            let n = |k: Kind| f.info.kinds.get(&k).copied().unwrap_or(0);
            // 2 storeys × (4 + 2 + 4)
            assert_eq!(n(Kind::Wall), 20);
            assert_eq!((n(Kind::Door), n(Kind::Window), n(Kind::Column)), (13, 12, 16));
            assert_eq!((n(Kind::Floor), n(Kind::Roof), n(Kind::Helper)), (2, 1, 6));
            assert_eq!((n(Kind::Duct), n(Kind::DuctFitting), n(Kind::Terminal)), (12 + 11, 8, 11 + 6));
            assert_eq!((n(Kind::Equip), n(Kind::Pipe), n(Kind::Sprinkler)), (3, 5 + 1 + 2 * 25, 24));
            assert_eq!((n(Kind::Tray), n(Kind::Panel), n(Kind::Light)), (2, 2, 30));
            assert_eq!(n(Kind::Other), 0);
            // the roof is the only thing that is hidden
            let off = f.hidden_in_file();
            assert_eq!(off.len(), 1);
            assert_eq!(f.info.items[f.items_in(off[0]).start].kind, Kind::Roof);
        }
    }

    #[test]
    fn a_model_in_survey_coordinates_has_its_levels_where_its_shapes_are() {
        let by = [203_456_000.0, 551_234_000.0, 31_500.0];
        let plain = Loaded::read(&coordination(false)).unwrap();
        assert_eq!(plain.info.lift, 0.0);
        let f = Loaded::read(&coordination_at(false, by, true)).unwrap();
        assert!((f.info.lift - 31_500.0).abs() < 1.0, "{}", f.info.lift);
        let levels: Vec<i64> = f.info.levels.iter().map(|l| l.1.round() as i64).collect();
        assert_eq!(levels, [31_500, 35_500, 39_500]);
        // the marker 3 km away is no part of the building: the box is the one of the example
        let ((a, b), (c, d)) = (plain.body(), f.body());
        for k in 0..3 {
            assert!(((c[k] - a[k]) * FT - by[k]).abs() < 1.0 && ((d[k] - b[k]) * FT - by[k]).abs() < 1.0, "{k}: {a:?} {b:?} / {c:?} {d:?}");
        }
        assert!((0..2).all(|k| (f.m.hi[k] - f.m.lo[k]) * FT > (d[k] - c[k]) * FT + 1_500_000.0));
    }

    #[test]
    fn plates_are_closed() {
        let vol = |s: &Shape| {
            let Shape::Solid(p, f) = s else { panic!() };
            let p: Vec<[f64; 3]> = p.iter().map(|p| p.map(|v| v as f64 * FT / 1000.0)).collect();
            let mut v = 0.0;
            let mut n = [0.0; 3];
            for q in f {
                for k in 1..q.len() - 1 {
                    let [a, b, c] = [p[q[0]], p[q[k]], p[q[k + 1]]];
                    let x = [b[1] * c[2] - b[2] * c[1], b[2] * c[0] - b[0] * c[2], b[0] * c[1] - b[1] * c[0]];
                    v += (a[0] * x[0] + a[1] * x[1] + a[2] * x[2]) / 6.0;
                    let (d, e) = ([b[0] - a[0], b[1] - a[1], b[2] - a[2]], [c[0] - a[0], c[1] - a[1], c[2] - a[2]]);
                    let y = [d[1] * e[2] - d[2] * e[1], d[2] * e[0] - d[0] * e[2], d[0] * e[1] - d[1] * e[0]];
                    (0..3).for_each(|k| n[k] += y[k]);
                }
            }
            assert!(n.iter().all(|v| v.abs() < 1e-6), "{n:?}");
            v
        };
        // 10 × 4 × 0.2 without a door and a window
        let s = plate((0.0, 10_000.0), (0.0, 4000.0), 200.0, &[[1000.0, 0.0, 2000.0, 2000.0], [5000.0, 1000.0, 7000.0, 2000.0]], |u, v, w| [u, -w, v]);
        assert!((vol(&s) - (40.0 - 2.0 - 2.0) * 0.2).abs() < 1e-4, "{}", vol(&s));
    }
}
