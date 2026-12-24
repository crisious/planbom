//! Where each piece of geometry stands, which node it belongs to and its colour.

use super::container::le32;
use super::object::{skip_material_json, Attrs, Ptr, Rd, Res, Val};
use super::{Book, Frag, Pose};

#[derive(Default)]
pub struct Placed {
    pub frags: Vec<Frag>,
    pub poses: Vec<Pose>,
    pub err: Option<String>,
}

/// Colour of things that have no material
const PLAIN: [u8; 4] = [0xC0, 0xC0, 0xC0, 0xFF];

struct Parser<'a, 'b> {
    r: Rd<'a>,
    a: Attrs<'b>,
    version: i32,
    /// The order of the parts of a look before this was understood better
    old_rule: bool,
    out: Placed,
    looks: Vec<[u8; 4]>,
    /// (record, its middle)
    geos: Vec<(u32, [f64; 3])>,
}

pub fn read(d: &[u8], shared: usize, version: i32) -> Placed {
    let first = attempt(d, shared, version, false);
    if first.err.is_none() {
        return first;
    }
    let second = attempt(d, shared, version, true);
    if second.err.is_none() || second.frags.len() > first.frags.len() {
        second
    } else {
        first
    }
}

fn attempt(d: &[u8], shared: usize, version: i32, old_rule: bool) -> Placed {
    // a zero may stand between the count and the first piece
    let padded = le32(d, 4) == Some(0) && le32(d, 8) == Some(100) && le32(d, 12) == Some(13);
    let mut book = Book::new();
    let mut p = Parser { r: Rd::new(d, "pieces"), a: Attrs { book: &mut book, shared, depth: 0 }, version, old_rule, out: Placed::default(), looks: vec![], geos: vec![] };
    let n = match p.r.count(40) {
        Ok(n) => n,
        Err(e) => {
            p.out.err = Some(e);
            return p.out;
        }
    };
    if padded {
        p.r.pos += 4;
    }
    p.out.frags.reserve(n);
    for _ in 0..n {
        match p.frag() {
            Ok(f) => p.out.frags.push(f),
            Err(e) => {
                p.out.err = Some(e);
                break;
            }
        }
    }
    p.out
}

impl Parser<'_, '_> {
    fn frag(&mut self) -> Res<Frag> {
        let Ptr::New(13, me) = self.r.ptr()? else { return self.r.fail("piece expected") };
        self.r.f64()?;
        for _ in 0..3 {
            self.r.i32()?;
        }
        let node = self.r.i32()?.max(0) as u32;
        let pose = match self.r.ptr()? {
            Ptr::Null => None,
            Ptr::Old(_, Val::Pose(p)) => Some(p),
            Ptr::New(c @ 14..=17, i) => {
                let p = self.pose(c)?;
                self.r.done(i, Val::Pose(p));
                Some(p)
            }
            _ => return self.r.fail("placement expected"),
        };
        let look = match self.r.ptr()? {
            Ptr::Old(_, Val::Look(l)) => l,
            Ptr::New(55, i) => {
                let c = self.look()?;
                self.looks.push(c);
                let l = self.looks.len() as u32 - 1;
                self.r.done(i, Val::Look(l));
                l
            }
            _ => return self.r.fail("look expected"),
        };
        let geo = match self.r.ptr()? {
            Ptr::Old(_, Val::Geo(g)) => g,
            Ptr::New(93, i) => {
                for _ in 0..6 {
                    self.r.f32()?;
                }
                let c = [self.r.real()?, self.r.real()?, self.r.real()?];
                self.r.i32()?;
                self.r.i32()?;
                let rec = self.r.i32()?;
                self.geos.push(((rec - 1).max(-1) as u32, c));
                let g = self.geos.len() as u32 - 1;
                self.r.done(i, Val::Geo(g));
                g
            }
            _ => return self.r.fail("geometry expected"),
        };
        self.r.done(me, Val::Skip);
        let (rec, middle) = self.geos[geo as usize];
        let pose = match pose {
            Some(p) => p,
            None => self.add_pose(Pose { m: UNIT, t: middle, flip: false }),
        };
        Ok(Frag { node, rec, pose, rgba: self.looks[look as usize] })
    }

    fn add_pose(&mut self, p: Pose) -> u32 {
        self.out.poses.push(p);
        self.out.poses.len() as u32 - 1
    }

    fn pose(&mut self, class: i32) -> Res<u32> {
        let r = &mut self.r;
        let p = if class == 17 {
            let mut m = [[0f32; 3]; 3];
            for row in &mut m {
                *row = [r.f32()?, r.f32()?, r.f32()?];
                r.f32()?;
            }
            r.f32()?;
            let t = [r.real()?, r.real()?, r.real()?];
            Pose { m, t, flip: det(&m) < 0.0 }
        } else {
            let t = [r.real()?, r.real()?, r.real()?];
            let q = if class >= 15 { [r.real()?, r.real()?, r.real()?, r.real()?] } else { [0.0, 0.0, 0.0, 1.0] };
            let s = if class == 16 { r.real()? } else { 1.0 };
            let m = turn(q, s);
            Pose { m, t, flip: s < 0.0 }
        };
        Ok(self.add_pose(p))
    }

    /// Colour and transparency; what else belongs to a look is stepped over.
    fn look(&mut self) -> Res<[u8; 4]> {
        let flags = self.r.i32()?;
        let mut c = PLAIN;
        if flags & 1 != 0 || self.old_rule {
            c = match self.r.ptr()? {
                Ptr::Old(_, Val::Look(l)) => self.looks[l as usize],
                Ptr::New(54, i) => {
                    let mut v = [0f32; 14];
                    for x in &mut v {
                        *x = self.r.f32()?;
                    }
                    let b = |x: f32| (x.clamp(0.0, 1.0) * 255.0).round() as u8;
                    let c = [b(v[3]), b(v[4]), b(v[5]), b(1.0 - v[13])];
                    self.looks.push(c);
                    let l = self.looks.len() as u32 - 1;
                    self.r.done(i, Val::Look(l));
                    c
                }
                _ => return self.r.fail("material expected"),
            };
        }
        if self.old_rule {
            if flags & 32 != 0 {
                let new = self.r.at(0) == Some(self.r.next_id());
                self.asset()?;
                if flags == 0x71 {
                    self.r.i32()?;
                }
                let n = self.r.next_id();
                if (flags == 0x61 && (self.r.at(0) == Some(0) || self.r.words(&[1, n, 93]))) || (new && self.r.words(&[0, n, 93])) {
                    self.r.i32()?;
                }
            }
            return Ok(c);
        }
        if flags & 32 != 0 {
            self.asset()?;
        }
        for bit in [64, 2, 4, if self.version == 0 || self.version >= 405 { 8 } else { 2 }] {
            if flags & bit != 0 {
                self.r.i32()?;
            }
        }
        Ok(c)
    }

    fn asset(&mut self) -> Res<()> {
        if !self.r.is_ptr(182) && self.a.shared_number(&self.r) {
            self.r.i32()?;
            return Ok(());
        }
        match self.r.ptr()? {
            Ptr::New(185, i) => {
                skip_material_json(&mut self.r)?;
                self.r.done(i, Val::Skip);
                Ok(())
            }
            Ptr::New(182, i) => {
                let v = self.a.body(&mut self.r, 182)?;
                self.r.done(i, v);
                Ok(())
            }
            Ptr::New(c, _) => self.r.fail(&format!("look of kind {c}")),
            _ => Ok(()),
        }
    }
}

const UNIT: [[f32; 3]; 3] = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];

fn det(m: &[[f32; 3]; 3]) -> f32 {
    let [a, b, c] = m;
    a[0] * (b[1] * c[2] - b[2] * c[1]) + a[1] * (b[2] * c[0] - b[0] * c[2]) + a[2] * (b[0] * c[1] - b[1] * c[0])
}

/// The images of the three axes under a turn (x, y, z, w) and a scale.
fn turn(q: [f64; 4], s: f64) -> [[f32; 3]; 3] {
    let n = (q[0] * q[0] + q[1] * q[1] + q[2] * q[2] + q[3] * q[3]).sqrt();
    if n < 1e-12 {
        return UNIT;
    }
    let [x, y, z, w] = [q[0] / n, q[1] / n, q[2] / n, q[3] / n];
    let f = |v: f64| (v * s) as f32;
    [
        [f(1.0 - 2.0 * (y * y + z * z)), f(2.0 * (x * y + z * w)), f(2.0 * (x * z - y * w))],
        [f(2.0 * (x * y - z * w)), f(1.0 - 2.0 * (x * x + z * z)), f(2.0 * (y * z + x * w))],
        [f(2.0 * (x * z + y * w)), f(2.0 * (y * z - x * w)), f(1.0 - 2.0 * (x * x + y * y))],
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_quarter_turn_moves_x_to_y() {
        let h = std::f64::consts::FRAC_1_SQRT_2;
        let p = Pose { m: turn([0.0, 0.0, h, h], 2.0), t: [10.0, 20.0, 30.0], flip: false };
        let w = p.apply([1.0, 0.0, 0.5]);
        assert!((w[0] - 10.0).abs() < 1e-6 && (w[1] - 22.0).abs() < 1e-6 && (w[2] - 31.0).abs() < 1e-6, "{w:?}");
        assert!(det(&p.m) > 0.0);
        assert!(det(&turn([0.0, 0.0, 0.0, 1.0], -1.0)) < 0.0);
    }
}
