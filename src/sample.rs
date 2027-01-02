//! Sample school building with HVAC, piping and electrical layout.

use crate::i18n::t;
use crate::model::*;

struct B<'a> {
    p: &'a mut Project,
    l: usize,
}

impl<'a> B<'a> {
    fn wall(&mut self, a: P2, b: P2, wt: WallType, h: f32) -> u64 {
        self.p.add(self.l, Kind::Wall { a, b, t: wt.thickness(), h, wt })
    }
    fn door(&mut self, host: u64, d: f32, w: f32, flip: bool) {
        self.p.add(self.l, Kind::Door { host, d, w, h: 2100.0, flip });
    }
    fn window(&mut self, host: u64, d: f32, w: f32) {
        self.p.add(self.l, Kind::Window { host, d, w, h: 1800.0, sill: 900.0 });
    }
    fn duct(&mut self, a: P2, b: P2, w: f32, h: f32, z: f32, sys: DuctSys) {
        self.p.add(self.l, Kind::Duct { a, b, w, h, z, sys });
    }
    fn pipe(&mut self, a: P2, b: P2, dia: f32, z: f32, sys: PipeSys) {
        self.p.add(self.l, Kind::Pipe { a, b, dia, z, sys });
    }
    fn term(&mut self, p: P2, size: f32, flow: f32, sys: DuctSys) {
        self.p.add(self.l, Kind::Terminal { p, size, flow, z: 2700.0, sys });
    }
    fn room(&mut self, a: P2, b: P2, name: &str, num: &str) {
        self.p.add(self.l, Kind::Room { a, b, name: name.into(), num: num.into() });
    }
}

pub const XS: [f32; 7] = [0.0, 8000.0, 16000.0, 24000.0, 32000.0, 40000.0, 48000.0];
pub const YS: [f32; 4] = [0.0, 8000.0, 11000.0, 20000.0];

pub fn sample_project() -> Project {
    let mut p = Project {
        web_file: None,
        name: t("학교 증축 - 기계설비", "School Extension - MEP").into(),
        levels: vec![
            Level { name: t("1층", "Level 1").into(), elev: 0.0, height: 4000.0 },
            Level { name: t("2층", "Level 2").into(), elev: 4000.0, height: 4000.0 },
            Level { name: t("지붕", "Roof").into(), elev: 8000.0, height: 3000.0 },
        ],
        views: vec![],
        elements: vec![],
        next_id: 1,
        underlays: Default::default(),
        prices: Default::default(),
        example_prices: Default::default(),
        parts: vec![],
        bom_draft: None,
        cad_qty: vec![],
        nwlinks: vec![],
        ifc_assumed_heights: Vec::new(),
        run_table: Default::default(),
        guid: String::new(),
        ifc_guids: Default::default(),
        cobie: Default::default(),
    };
    p.make_default_views();

    // Grids (on level 0, shown on every level)
    let letters = ["A", "B", "C", "D", "E", "F", "G"];
    for (i, x) in XS.iter().enumerate() {
        p.add(0, Kind::Grid { a: p2(*x, -3200.0), b: p2(*x, 23200.0), label: letters[i].into() });
    }
    for (i, y) in YS.iter().enumerate() {
        p.add(0, Kind::Grid { a: p2(-3200.0, *y), b: p2(51200.0, *y), label: format!("{}", i + 1) });
    }

    for level in 0..2 {
        floor(&mut p, level);
    }
    roof(&mut p, 2);

    // Annotations on level 1
    p.add(0, Kind::Dim { a: p2(0.0, 0.0), b: p2(8000.0, 0.0), off: -1600.0 });
    p.add(0, Kind::Dim { a: p2(8000.0, 0.0), b: p2(16000.0, 0.0), off: -1600.0 });
    p.add(0, Kind::Dim { a: p2(0.0, 0.0), b: p2(48000.0, 0.0), off: -2400.0 });
    p.add(0, Kind::Dim { a: p2(48000.0, 0.0), b: p2(48000.0, 8000.0), off: -1600.0 });
    p.add(0, Kind::Dim { a: p2(48000.0, 8000.0), b: p2(48000.0, 11000.0), off: -1600.0 });
    p.add(0, Kind::Dim { a: p2(48000.0, 11000.0), b: p2(48000.0, 20000.0), off: -1600.0 });
    // illustrative unit prices so the schedules show amounts out of the box
    // a small library of modelled parts, ready to place
    p.parts = crate::parts::sample_library(&mut p.next_id);
    p.prices = crate::schedule::example_prices_for(&p);
    p.example_prices=p.prices.keys().cloned().collect();
    p
}

fn floor(p: &mut Project, l: usize) {
    let mut b = B { p, l };
    let h = 4000.0;
    let pre = if l == 0 { 100 } else { 200 };

    // exterior walls
    let south = b.wall(p2(0.0, 0.0), p2(48000.0, 0.0), WallType::Ext300, h);
    let east = b.wall(p2(48000.0, 0.0), p2(48000.0, 20000.0), WallType::Ext300, h);
    let north = b.wall(p2(48000.0, 20000.0), p2(0.0, 20000.0), WallType::Ext300, h);
    let west = b.wall(p2(0.0, 20000.0), p2(0.0, 0.0), WallType::Ext300, h);
    // corridor walls
    let cs = b.wall(p2(0.0, 8000.0), p2(48000.0, 8000.0), WallType::Int200, h);
    let cn = b.wall(p2(0.0, 11000.0), p2(48000.0, 11000.0), WallType::Int200, h);
    // partitions
    for x in &XS[1..6] {
        b.wall(p2(*x, 0.0), p2(*x, 8000.0), WallType::Int200, h);
        b.wall(p2(*x, 11000.0), p2(*x, 20000.0), WallType::Int200, h);
    }
    // doors
    for i in 0..6 {
        let x0 = XS[i];
        if i < 5 {
            b.door(cs, x0 + 6800.0, 900.0, true);
        } else {
            b.door(cs, x0 + 1300.0, 1200.0, true);
        }
        b.door(cn, x0 + 1200.0, 900.0, false);
    }
    if l == 0 {
        b.door(west, 20000.0 - 9500.0, 1800.0, true);
        b.door(east, 9500.0, 1800.0, true);
    }
    // windows
    for i in 0..6 {
        let x0 = XS[i];
        if i < 5 {
            b.window(south, x0 + 2000.0, 2400.0);
            b.window(south, x0 + 6000.0, 2400.0);
        } else {
            b.window(south, x0 + 4000.0, 1500.0);
        }
        b.window(north, 48000.0 - (x0 + 2000.0), 2400.0);
        b.window(north, 48000.0 - (x0 + 6000.0), 2400.0);
    }
    b.window(west, 20000.0 - 4000.0, 2400.0);
    b.window(west, 20000.0 - 15500.0, 2400.0);
    b.window(east, 15500.0, 2400.0);
    // columns
    for x in XS {
        for y in YS {
            b.p.add(l, Kind::Column { p: p2(x, y), w: 500.0, d: 500.0, h });
        }
    }
    // rooms
    let south_names = [
        t("교실", "Classroom"),
        t("교실", "Classroom"),
        t("교실", "Classroom"),
        t("교실", "Classroom"),
        t("음악실", "Music Room"),
        t("기계실", "Mechanical"),
    ];
    let north_names = [
        t("교실", "Classroom"),
        t("교실", "Classroom"),
        t("교실", "Classroom"),
        t("과학실", "Science Lab"),
        t("교무실", "Staff Room"),
        t("화장실", "Toilets"),
    ];
    for i in 0..6 {
        let x0 = XS[i];
        let lx = if i == 0 { 150.0 } else { 100.0 };
        let rx = if i == 5 { 150.0 } else { 100.0 };
        b.room(p2(x0 + lx, 150.0), p2(x0 + 8000.0 - rx, 7900.0), south_names[i], &format!("{}", pre + 1 + i));
        b.room(p2(x0 + lx, 11100.0), p2(x0 + 8000.0 - rx, 19850.0), north_names[i], &format!("{}", pre + 7 + i));
    }
    b.room(p2(150.0, 8100.0), p2(47850.0, 10900.0), t("복도", "Corridor"), &format!("{}", pre + 13));

    // ---------------- HVAC ----------------
    let zs = 2950.0; // supply duct centre
    let zr = 3350.0; // return duct centre
    let sup = DuctSys::Supply;
    let ret = DuctSys::Return;
    let ym = 9300.0; // supply main
    let yr = 10250.0; // return main
    if l == 0 {
        b.p.add(
            l,
            Kind::Equip {
                p: p2(44000.0, 3000.0),
                w: 5000.0,
                d: 2000.0,
                h: 2000.0,
                rot: 0.0,
                et: EquipType::Ahu,
                name: "AHU-1".into(),
            },
        );
    }
    // supply main with reducing sizes
    b.duct(p2(43000.0, 4000.0), p2(43000.0, ym), 800.0, 400.0, zs, sup);
    b.duct(p2(43000.0, ym), p2(30000.0, ym), 800.0, 400.0, zs, sup);
    b.duct(p2(30000.0, ym), p2(16000.0, ym), 600.0, 400.0, zs, sup);
    b.duct(p2(16000.0, ym), p2(4000.0, ym), 400.0, 300.0, zs, sup);
    // return main
    b.duct(p2(45500.0, 4000.0), p2(45500.0, yr), 600.0, 300.0, zr, ret);
    b.duct(p2(45500.0, yr), p2(1000.0, yr), 600.0, 300.0, zr, ret);

    for i in 0..5 {
        let x0 = XS[i];
        let xc = x0 + 4000.0;
        // south classroom: branch, cross, drops, diffusers
        let yc = 4000.0;
        b.duct(p2(xc, ym), p2(xc, yc), 400.0, 250.0, zs, sup);
        b.duct(p2(xc, yc), p2(x0 + 2000.0, yc), 300.0, 250.0, zs, sup);
        b.duct(p2(xc, yc), p2(x0 + 6000.0, yc), 300.0, 250.0, zs, sup);
        for xx in [x0 + 2000.0, x0 + 6000.0] {
            b.duct(p2(xx, yc), p2(xx, 2000.0), 250.0, 200.0, zs, sup);
            b.duct(p2(xx, yc), p2(xx, 6000.0), 250.0, 200.0, zs, sup);
            b.term(p2(xx, 2000.0), 600.0, 450.0, sup);
            b.term(p2(xx, 6000.0), 600.0, 450.0, sup);
        }
        // north room
        let yn = 15500.0;
        b.duct(p2(xc, ym), p2(xc, yn), 400.0, 250.0, zs, sup);
        b.duct(p2(xc, yn), p2(x0 + 2000.0, yn), 300.0, 250.0, zs, sup);
        b.duct(p2(xc, yn), p2(x0 + 6000.0, yn), 300.0, 250.0, zs, sup);
        for xx in [x0 + 2000.0, x0 + 6000.0] {
            b.duct(p2(xx, yn), p2(xx, 13250.0), 250.0, 200.0, zs, sup);
            b.duct(p2(xx, yn), p2(xx, 17750.0), 250.0, 200.0, zs, sup);
            b.term(p2(xx, 13250.0), 600.0, 450.0, sup);
            b.term(p2(xx, 17750.0), 600.0, 450.0, sup);
        }
        // return grilles
        b.duct(p2(x0 + 7000.0, yr), p2(x0 + 7000.0, 6800.0), 400.0, 250.0, zr, ret);
        b.term(p2(x0 + 7000.0, 6800.0), 600.0, 1500.0, ret);
        b.duct(p2(x0 + 1000.0, yr), p2(x0 + 1000.0, 12400.0), 400.0, 250.0, zr, ret);
        b.term(p2(x0 + 1000.0, 12400.0), 600.0, 1500.0, ret);
    }
    // toilet exhaust with inline fan
    let ex = DuctSys::Exhaust;
    b.p.add(
        l,
        Kind::Equip {
            p: p2(46600.0, 18400.0),
            w: 900.0,
            d: 900.0,
            h: 600.0,
            rot: 0.0,
            et: EquipType::Fan,
            name: format!("EF-{}", l + 1),
        },
    );
    b.duct(p2(42000.0, 15500.0), p2(46150.0, 15500.0), 300.0, 200.0, zs, ex);
    b.duct(p2(46150.0, 15500.0), p2(46150.0, 17950.0), 300.0, 200.0, zs, ex);
    b.duct(p2(42000.0, 15500.0), p2(42000.0, 13300.0), 250.0, 200.0, zs, ex);
    b.term(p2(42000.0, 13300.0), 600.0, 300.0, ex);
    b.duct(p2(42000.0, 15500.0), p2(42000.0, 17700.0), 250.0, 200.0, zs, ex);
    b.term(p2(42000.0, 17700.0), 600.0, 300.0, ex);

    // ---------------- Piping ----------------
    b.pipe(p2(42000.0, 4000.0), p2(42000.0, 8600.0), 80.0, 3200.0, PipeSys::HwSupply);
    b.pipe(p2(42000.0, 8600.0), p2(2000.0, 8600.0), 80.0, 3200.0, PipeSys::HwSupply);
    b.pipe(p2(42300.0, 4000.0), p2(42300.0, 8750.0), 80.0, 3200.0, PipeSys::HwReturn);
    b.pipe(p2(42300.0, 8750.0), p2(2000.0, 8750.0), 80.0, 3200.0, PipeSys::HwReturn);
    b.pipe(p2(1000.0, 10750.0), p2(47000.0, 10750.0), 100.0, 3500.0, PipeSys::Fire);
    let mut x = 2500.0;
    while x < 47000.0 {
        b.p.add(l, Kind::Sprinkler { p: p2(x, 10750.0), z: 2700.0 });
        x += 3000.0;
    }
    // FCU at the west end of the corridor, fed by the hydronic pipes
    b.p.add(
        l,
        Kind::Equip {
            p: p2(1400.0, 8700.0),
            w: 1200.0,
            d: 600.0,
            h: 300.0,
            rot: 0.0,
            et: EquipType::Fcu,
            name: format!("FCU-{}01", l + 1),
        },
    );

    // ---------------- Electrical ----------------
    b.p.add(l, Kind::Tray { a: p2(1000.0, 8300.0), b: p2(46500.0, 8300.0), w: 300.0, h: 100.0, z: 3600.0, sys: crate::model::TraySys::Power });
    b.p.add(l, Kind::Tray { a: p2(46500.0, 8300.0), b: p2(46500.0, 6400.0), w: 300.0, h: 100.0, z: 3600.0, sys: crate::model::TraySys::Power });
    b.p.add(
        l,
        Kind::Panel { p: p2(46500.0, 6000.0), w: 800.0, d: 300.0, h: 1800.0, rot: 0.0, name: format!("EP-{}", l + 1) },
    );
    for i in 0..6 {
        let x0 = XS[i];
        for (ylo, yhi) in [(150.0, 7900.0), (11100.0, 19850.0)] {
            if i == 5 && ylo < 1000.0 {
                continue;
            }
            let yc = (ylo + yhi) * 0.5;
            for xx in [x0 + 2000.0, x0 + 4000.0, x0 + 6000.0] {
                for yy in [yc - 2000.0, yc + 2000.0] {
                    b.p.add(l, Kind::Light { p: p2(xx, yy), w: 1200.0, d: 300.0, z: 2700.0, rot: std::f32::consts::FRAC_PI_2 });
                }
            }
        }
    }
}

fn roof(p: &mut Project, l: usize) {
    let mut b = B { p, l };
    let h = 1100.0;
    b.wall(p2(0.0, 0.0), p2(48000.0, 0.0), WallType::Parapet, h);
    b.wall(p2(48000.0, 0.0), p2(48000.0, 20000.0), WallType::Parapet, h);
    b.wall(p2(48000.0, 20000.0), p2(0.0, 20000.0), WallType::Parapet, h);
    b.wall(p2(0.0, 20000.0), p2(0.0, 0.0), WallType::Parapet, h);
    b.p.add(
        l,
        Kind::Equip {
            p: p2(36000.0, 5000.0),
            w: 3200.0,
            d: 1600.0,
            h: 2000.0,
            rot: 0.0,
            et: EquipType::Chiller,
            name: "CH-1".into(),
        },
    );
    for (i, x) in [10000.0, 26000.0].iter().enumerate() {
        b.p.add(
            l,
            Kind::Equip {
                p: p2(*x, 15000.0),
                w: 900.0,
                d: 900.0,
                h: 900.0,
                rot: 0.0,
                et: EquipType::Fan,
                name: format!("EF-R{}", i + 1),
            },
        );
    }
    b.p.add(l, Kind::Equip { p: p2(38500.0, 3200.0), w: 800.0, d: 500.0, h: 600.0, rot: 0.0, et: EquipType::Pump, name: "P-1".into() });
    b.p.add(l, Kind::Equip { p: p2(39600.0, 3200.0), w: 800.0, d: 500.0, h: 600.0, rot: 0.0, et: EquipType::Pump, name: "P-2".into() });
    b.pipe(p2(38500.0, 3450.0), p2(38500.0, 4200.0), 100.0, 400.0, PipeSys::HwSupply);
    b.pipe(p2(39600.0, 3450.0), p2(39600.0, 4200.0), 100.0, 400.0, PipeSys::HwReturn);
}
