//! Numbers, texts and objects inside an unpacked piece. Objects are numbered from 100 in the
//! order they start, and a later one can point back to an earlier one.

use super::{Book, Prop, Tab, PV};

/// What went wrong and where, for the details line of a message.
pub type Res<T> = Result<T, String>;

/// What an object that has been read left behind.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Val {
    /// Still being read
    Open,
    /// Read, of no interest
    Skip,
    Key(u32),
    Tab(u32),
    Mat(u32),
    Node(u32),
    Pose(u32),
    Look(u32),
    Geo(u32),
}

pub enum Ptr {
    Null,
    Old(i32, Val),
    New(i32, usize),
}

pub struct Rd<'a> {
    pub d: &'a [u8],
    pub pos: usize,
    objs: Vec<(i32, Val)>,
    what: &'static str,
}

#[derive(Clone, Copy)]
pub struct Mark(usize, usize);

impl<'a> Rd<'a> {
    pub fn new(d: &'a [u8], what: &'static str) -> Self {
        Rd { d, pos: 0, objs: vec![], what }
    }
    pub fn next_id(&self) -> i32 {
        100 + self.objs.len() as i32
    }
    pub fn fail<T>(&self, why: &str) -> Res<T> {
        Err(format!("{} {}: {why}", self.what, self.pos))
    }
    pub fn save(&self) -> Mark {
        Mark(self.pos, self.objs.len())
    }
    pub fn back(&mut self, m: Mark) {
        self.pos = m.0;
        self.objs.truncate(m.1);
    }
    /// The whole number `off` bytes further on.
    pub fn at(&self, off: usize) -> Option<i32> {
        super::container::le32(self.d, self.pos + off)
    }
    pub fn left(&self) -> usize {
        self.d.len().saturating_sub(self.pos)
    }

    pub fn i32(&mut self) -> Res<i32> {
        match self.at(0) {
            Some(v) => {
                self.pos += 4;
                Ok(v)
            }
            None => self.fail("ends early"),
        }
    }
    pub fn f32(&mut self) -> Res<f32> {
        let v = f32::from_bits(self.i32()? as u32);
        if v.is_finite() {
            Ok(v)
        } else {
            self.fail("not a number")
        }
    }
    fn align8(&mut self) -> Res<()> {
        if self.pos % 8 == 4 && self.i32()? != 0 {
            return self.fail("alignment");
        }
        Ok(())
    }
    pub fn f64(&mut self) -> Res<f64> {
        Ok(f64::from_bits(self.i64()? as u64))
    }
    pub fn real(&mut self) -> Res<f64> {
        let v = self.f64()?;
        if v.is_finite() {
            Ok(v)
        } else {
            self.fail("not a number")
        }
    }
    pub fn i64(&mut self) -> Res<i64> {
        self.align8()?;
        match super::container::le64(self.d, self.pos) {
            Some(v) => {
                self.pos += 8;
                Ok(v)
            }
            None => self.fail("ends early"),
        }
    }
    pub fn skip_f64(&mut self, n: usize) -> Res<()> {
        for _ in 0..n {
            self.i64()?;
        }
        Ok(())
    }
    /// Step over `n` bytes and the zeros after them up to a multiple of 4.
    pub fn skip(&mut self, n: i64) -> Res<&'a [u8]> {
        let Ok(n) = usize::try_from(n) else { return self.fail("negative length") };
        if n > self.left() || n.div_ceil(4) * 4 > self.left() {
            return self.fail("text is longer than the data");
        }
        let b = &self.d[self.pos..self.pos + n];
        let end = self.pos + n.div_ceil(4) * 4;
        if self.d[self.pos + n..end].iter().any(|x| *x != 0) {
            return self.fail("text filler");
        }
        self.pos = end;
        Ok(b)
    }
    /// A text, None when the file has none at all here.
    pub fn bytes(&mut self) -> Res<Option<&'a [u8]>> {
        let n = self.i32()?;
        if n == -1 {
            return Ok(None);
        }
        self.skip(n as i64).map(Some)
    }
    pub fn text(&mut self, book: &mut Book) -> Res<Option<u32>> {
        Ok(self.bytes()?.map(|b| match std::str::from_utf8(b) {
            Ok(s) => book.put(s),
            Err(_) => book.put(&decode(b)),
        }))
    }
    /// How many things follow, each at least `min` bytes long.
    pub fn count(&mut self, min: usize) -> Res<usize> {
        let n = self.i32()?;
        if n < 0 || (n as u64) * (min as u64) > self.left() as u64 {
            return self.fail("count");
        }
        Ok(n as usize)
    }
    pub fn words(&self, w: &[i32]) -> bool {
        w.iter().enumerate().all(|(i, v)| self.at(4 * i) == Some(*v))
    }
    /// Does an object of this class, new or known, come next?
    pub fn is_ptr(&self, class: i32) -> bool {
        let (Some(lead), Some(b)) = (self.at(0), self.at(4)) else { return false };
        if lead == self.next_id() {
            return b == class;
        }
        lead == 1 && b >= 100 && self.objs.get((b - 100) as usize).is_some_and(|o| o.0 == class && o.1 != Val::Open)
    }
    pub fn ptr(&mut self) -> Res<Ptr> {
        let lead = self.i32()?;
        if lead == 0 {
            return Ok(Ptr::Null);
        }
        if lead == 1 {
            let id = self.i32()?;
            return match self.objs.get(id.wrapping_sub(100) as usize) {
                Some((_, Val::Open)) => self.fail("points to an unfinished object"),
                Some((c, v)) if id >= 100 => Ok(Ptr::Old(*c, *v)),
                _ => self.fail("points to an unknown object"),
            };
        }
        if lead != self.next_id() {
            return self.fail(&format!("object {lead}, not {}", self.next_id()));
        }
        let class = self.i32()?;
        self.objs.push((class, Val::Open));
        Ok(Ptr::New(class, self.objs.len() - 1))
    }
    pub fn done(&mut self, i: usize, v: Val) {
        if let Some(o) = self.objs.get_mut(i) {
            o.1 = v;
        }
    }
    /// A number taken by something that is not read.
    pub fn take_id(&mut self, v: Val) {
        self.objs.push((0, v));
    }
}

/// Text that is not plain UTF-8: some writers store the two halves of a rare character
/// separately, and old releases used the code page of the computer.
fn decode(b: &[u8]) -> String {
    if let Ok(s) = std::str::from_utf8(b) {
        return s.to_string();
    }
    if b.windows(3).any(|w| w[0] == 0xED && w[1] >= 0xA0) {
        let mut units: Vec<u16> = vec![];
        let mut p = 0;
        while p < b.len() {
            let w = b.get(p..p + 3);
            if let Some([0xED, y @ 0xA0..=0xBF, z @ 0x80..=0xBF]) = w {
                units.push(0xD000 | ((*y as u16 & 0x3F) << 6) | (*z as u16 & 0x3F));
                p += 3;
                continue;
            }
            let n = match b[p] {
                0..=0x7F => 1,
                0xC0..=0xDF => 2,
                0xE0..=0xEF => 3,
                _ => 4,
            };
            let end = (p + n).min(b.len());
            units.extend(String::from_utf8_lossy(&b[p..end]).encode_utf16());
            p = end;
        }
        return String::from_utf16_lossy(&units);
    }
    let (s, bad) = encoding_rs::EUC_KR.decode_without_bom_handling(b);
    if !bad {
        return s.to_string();
    }
    String::from_utf8_lossy(b).to_string()
}

/// Reads what hangs on a node: property tabs, materials, placements and so on.
pub struct Attrs<'b> {
    pub book: &'b mut Book,
    /// How many shared objects the file keeps apart
    pub shared: usize,
    pub depth: usize,
}

impl Attrs<'_> {
    pub fn key_opt(&mut self, r: &mut Rd) -> Res<Option<u32>> {
        match r.ptr()? {
            Ptr::Null => Ok(None),
            Ptr::Old(_, Val::Key(k)) => Ok(Some(k)),
            Ptr::New(52, i) => {
                let Val::Key(k) = self.body(r, 52)? else { return r.fail("name") };
                r.done(i, Val::Key(k));
                Ok(Some(k))
            }
            _ => r.fail("name expected"),
        }
    }
    pub fn key(&mut self, r: &mut Rd) -> Res<u32> {
        match self.key_opt(r)? {
            Some(k) => Ok(k),
            None => r.fail("name is missing"),
        }
    }

    /// Read the body of an object of this class.
    pub fn body(&mut self, r: &mut Rd, class: i32) -> Res<Val> {
        if self.depth > 40 {
            return r.fail("too deep");
        }
        self.depth += 1;
        let v = self.inner(r, class);
        self.depth -= 1;
        v
    }

    fn inner(&mut self, r: &mut Rd, class: i32) -> Res<Val> {
        match class {
            52 => {
                let shown = r.text(self.book)?;
                let internal = r.text(self.book)?;
                Ok(Val::Key(self.book.key(shown.or(internal).unwrap_or(0), internal.unwrap_or(0))))
            }
            86 => self.tab(r),
            // material: a name and its numbers (AutoCAD models have one more object in between)
            31 => {
                let name = r.text(self.book)?;
                if r.is_ptr(52) {
                    self.key(r)?;
                    r.i32()?;
                    r.skip_f64(14)?;
                } else {
                    r.skip_f64(15)?;
                }
                Ok(Val::Mat(name.unwrap_or(0)))
            }
            // placements as attributes: the geometry has its own
            39..=41 => {
                let name = r.bytes()?;
                if name.is_none() && r.is_ptr(52) {
                    self.key(r)?;
                } else {
                    r.i32()?;
                }
                r.i32()?;
                match class {
                    40 => r.skip_f64(3)?,
                    41 => r.skip_f64(7)?,
                    _ => {
                        r.skip_f64(12)?;
                        r.i32()?;
                    }
                }
                Ok(Val::Skip)
            }
            // web links
            79 => {
                r.bytes()?;
                r.i32()?;
                r.i32()?;
                let n = r.count(16)?;
                for _ in 0..n {
                    r.bytes()?;
                    r.bytes()?;
                    if let Ptr::New(c, i) = r.ptr()? {
                        let v = self.body(r, c)?;
                        r.done(i, v);
                    }
                    let points = r.count(24)?;
                    r.skip_f64(3 * points)?;
                }
                Ok(Val::Skip)
            }
            // a look: an asset here, or a number of a shared one
            200 => {
                r.bytes()?;
                let (x, y) = (r.i32()?, r.i32()?);
                let next = r.next_id();
                if x == 0 && y == 0 && (matches!(r.at(0), Some(-1 | 0)) || r.words(&[1, 0]) || r.words(&[1, next, 53])) {
                    r.i32()?;
                } else {
                    self.asset(r)?;
                }
                Ok(Val::Skip)
            }
            182 => self.old_asset(r),
            183 => {
                for _ in 0..3 {
                    r.bytes()?;
                }
                self.inside(r, &[183])?;
                Ok(Val::Skip)
            }
            185 => {
                skip_material_json(r)?;
                Ok(Val::Skip)
            }
            // the number of an element (a Revit id, an AutoCAD handle)
            66 => {
                r.bytes()?;
                let k = self.key(r)?;
                r.i32()?;
                let v = r.i64()?;
                Ok(self.single(k, None, PV::Int(v)))
            }
            70 => {
                let v = r.text(self.book)?;
                let k = self.key(r)?;
                r.i32()?;
                Ok(self.single(k, None, v.map(PV::Str).unwrap_or(PV::None)))
            }
            76 => {
                let label = r.text(self.book)?;
                let k = self.key(r)?;
                r.i32()?;
                let v = r.text(self.book)?;
                Ok(self.single(k, label, v.map(PV::Str).unwrap_or(PV::None)))
            }
            // who published the file, for whom and when
            92 => {
                r.bytes()?;
                self.key_opt(r)?;
                r.i32()?;
                r.i32()?;
                for _ in 0..4 {
                    r.bytes()?;
                }
                r.i64()?;
                r.i64()?;
                for _ in 0..4 {
                    r.bytes()?;
                }
                Ok(Val::Skip)
            }
            97 => {
                r.bytes()?;
                r.i32()?;
                r.i32()?;
                for _ in 0..5 {
                    for _ in 0..r.count(8)? {
                        r.bytes()?;
                        for _ in 0..r.count(12)? {
                            r.bytes()?;
                            match r.i32()? {
                                3 => r.skip_f64(1)?,
                                7 => r.skip_f64(3)?,
                                10 => {
                                    r.bytes()?;
                                }
                                _ => return r.fail("appearance"),
                            }
                        }
                    }
                }
                Ok(Val::Skip)
            }
            98 => {
                r.bytes()?;
                for _ in 0..3 {
                    r.i32()?;
                }
                r.bytes()?;
                for _ in 0..r.count(32)? {
                    r.bytes()?;
                    r.i32()?;
                    r.skip_f64(3)?;
                }
                Ok(Val::Skip)
            }
            _ => r.fail(&format!("unknown kind of object {class}")),
        }
    }

    fn single(&mut self, k: u32, label: Option<u32>, v: PV) -> Val {
        let (shown, internal) = self.book.key_pair(k);
        Val::Tab(self.book.one_prop(label.unwrap_or(shown), internal, k, v))
    }

    fn tab(&mut self, r: &mut Rd) -> Res<Val> {
        let name = r.text(self.book)?;
        let user = self.key(r)?;
        r.i32()?;
        let n = r.count(12)?;
        // collected first: names inside can bring objects of their own, but no other tab
        let mut props: Vec<Prop> = Vec::with_capacity(n.min(4096));
        for _ in 0..n {
            let key = self.key(r)?;
            let v = match r.i32()? {
                0 => PV::None,
                1 => PV::Num(r.f64()?),
                2 => PV::Int(r.i32()? as i64),
                3 => PV::Bool(r.i32()? != 0),
                4 | 9 => r.text(self.book)?.map(PV::Str).unwrap_or(PV::None),
                5 => PV::Time(r.i64()?),
                6 => PV::Len(r.f64()?),
                7 => PV::Angle(r.f64()?),
                8 => {
                    let k = self.key(r)?;
                    PV::Str(self.book.key_pair(k).0)
                }
                10 => PV::Area(r.f64()?),
                11 => PV::Vol(r.f64()?),
                t @ (12 | 13) => {
                    let mut s = String::from("(");
                    for i in 0..if t == 12 { 3 } else { 2 } {
                        let v = r.f64()?;
                        s += &format!("{}{:.3}", if i == 0 { "" } else { ", " }, v);
                    }
                    PV::Str(self.book.put(&(s + ")")))
                }
                15 => PV::Int(r.i64()?),
                t => return r.fail(&format!("unknown kind of value {t}")),
            };
            props.push(Prop { key, v });
        }
        let (shown, internal) = self.book.key_pair(user);
        let first = self.book.props.len() as u32;
        self.book.props.append(&mut props);
        self.book.tabs.push(Tab { name: name.unwrap_or(shown), internal, first, len: n as u32 });
        Ok(Val::Tab(self.book.tabs.len() as u32 - 1))
    }

    /// A pointer that may only lead to these classes and whose value does not matter.
    pub fn inside(&mut self, r: &mut Rd, classes: &[i32]) -> Res<()> {
        match r.ptr()? {
            Ptr::New(c, i) if classes.contains(&c) => {
                let v = self.body(r, c)?;
                r.done(i, v);
                Ok(())
            }
            Ptr::New(c, _) => r.fail(&format!("object of kind {c} in the wrong place")),
            _ => Ok(()),
        }
    }

    /// Where a look's asset stands: the asset itself, or the number of a shared one.
    pub fn asset(&mut self, r: &mut Rd) -> Res<()> {
        if !r.is_ptr(182) && self.shared_number(r) {
            r.i32()?;
            return Ok(());
        }
        self.inside(r, &[182, 185])
    }

    /// Is the next number one of a shared object?
    pub fn shared_number(&self, r: &Rd) -> bool {
        let Some(n) = r.at(0) else { return false };
        n >= 2 && !r.is_ptr(185) && (n < 100 || (n as usize) < self.shared)
    }

    /// The older form of a look: a list of typed values.
    fn old_asset(&mut self, r: &mut Rd) -> Res<Val> {
        r.bytes()?;
        r.bytes()?;
        for _ in 0..r.count(24)? {
            let kind = r.i32()?;
            r.i32()?;
            r.bytes()?;
            let choices = r.count(if kind == 9 || kind == 15 { 8 } else { 0 })?;
            r.i32()?;
            for _ in 0..r.count(8)? {
                self.inside(r, &[182])?;
            }
            match kind {
                2 | 6 | 16 => {
                    r.i32()?;
                }
                4 => r.skip_f64(4)?,
                8 => r.skip_f64(1)?,
                9 => r.skip_f64(choices)?,
                10 | 12 => {
                    r.bytes()?;
                }
                11 => {}
                15 => {
                    r.i32()?;
                    for _ in 0..choices {
                        r.i32()?;
                        r.bytes()?;
                    }
                }
                k => return r.fail(&format!("look value {k}")),
            }
        }
        self.inside(r, &[183])?;
        r.skip(16)?;
        for _ in 0..3 {
            for _ in 0..r.count(4)? {
                r.bytes()?;
            }
        }
        for _ in 0..3 {
            r.bytes()?;
        }
        Ok(Val::Skip)
    }
}

/// A look written as text (JSON), with the pictures it uses.
pub fn skip_material_json(r: &mut Rd) -> Res<()> {
    r.bytes()?;
    r.bytes()?;
    for _ in 0..r.count(12)? {
        r.bytes()?;
        let inside = r.i32()?;
        if inside != 0 && inside != 1 {
            return r.fail("look file");
        }
        r.bytes()?;
        if inside == 1 {
            r.bytes()?;
            let n = r.i64()?;
            r.skip(n)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn odd_texts_become_readable() {
        assert_eq!(decode("벽체".as_bytes()), "벽체"); // plain UTF-8 never gets here, but must survive
        let (b, _, _) = encoding_rs::EUC_KR.encode("사각 덕트");
        assert_eq!(decode(&b), "사각 덕트");
        // U+1F600 written as two halves of three bytes
        assert_eq!(decode(&[b'a', 0xED, 0xA0, 0xBD, 0xED, 0xB8, 0x80, b'b']), "a\u{1F600}b");
    }

    #[test]
    fn objects_are_numbered_and_found_again() {
        // [100][52]["ab"][null] [1][100] [0]
        let mut d = vec![];
        for v in [100i32, 52, 2] {
            d.extend(v.to_le_bytes());
        }
        d.extend(b"ab\0\0");
        for v in [-1i32, 1, 100, 0, 7] {
            d.extend(v.to_le_bytes());
        }
        let mut book = Book::new();
        let mut a = Attrs { book: &mut book, shared: 0, depth: 0 };
        let mut r = Rd::new(&d, "test");
        assert!(r.is_ptr(52));
        let k = a.key(&mut r).unwrap();
        assert!(r.is_ptr(52));
        assert_eq!(a.key(&mut r), Ok(k));
        assert_eq!(a.key_opt(&mut r), Ok(None));
        assert!(a.key(&mut r).is_err()); // 7 is no object
        assert_eq!((book.shown(k), book.internal(k)), ("ab", ""));
    }
}
