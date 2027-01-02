//! The geometry itself: triangles, lines and points in packed records.

use super::container::{inflate, le32, Container, Entry};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum RecKind {
    Tri,
    Line,
    Point,
    /// Nothing that can be drawn (text, a point cloud somewhere else, or unknown)
    None,
}

/// One piece of geometry, drawn at one or many places.
#[derive(Clone, Copy, Debug)]
pub struct Rec {
    pub kind: RecKind,
    pub v0: u32,
    pub vn: u32,
    pub i0: u32,
    pub ino: u32,
    pub lo: [f32; 3],
    pub hi: [f32; 3],
    /// Own colour of a line or point record
    pub rgba: Option<[u8; 4]>,
}

impl Rec {
    pub fn tri_count(&self) -> usize {
        if self.kind == RecKind::Tri {
            self.ino as usize / 3
        } else {
            0
        }
    }
    pub fn seg_count(&self) -> usize {
        if self.kind == RecKind::Line {
            self.ino as usize / 2
        } else {
            0
        }
    }
}

/// All records with their corners in common lists.
#[derive(Default)]
pub struct Geos {
    pub recs: Vec<Rec>,
    pub pos: Vec<[f32; 3]>,
    /// Direction of the surface at each corner, 127 long; zero when there is none
    pub nrm: Vec<[i8; 3]>,
    /// Numbers of corners inside the record: 3 for a triangle, 2 for a line
    pub idx: Vec<u32>,
}

impl Geos {
    pub fn verts(&self, r: &Rec) -> &[[f32; 3]] {
        &self.pos[r.v0 as usize..(r.v0 + r.vn) as usize]
    }
    pub fn normals(&self, r: &Rec) -> &[[i8; 3]] {
        &self.nrm[r.v0 as usize..(r.v0 + r.vn) as usize]
    }
    pub fn index(&self, r: &Rec) -> &[u32] {
        &self.idx[r.i0 as usize..(r.i0 + r.ino) as usize]
    }
}

/// How a file packs its records.
#[derive(Clone, Copy, Debug, PartialEq)]
struct How {
    /// Bits of a surface direction
    bits: u32,
    /// Plain lists instead of packed ones
    plain: bool,
    version: i32,
}

/// The unpacked records one behind the other, with the start and length of each.
fn records(c: &Container, e: &Entry) -> Result<(Vec<u8>, Vec<usize>, Vec<usize>), String> {
    let raw = c.raw(e);
    let table = c.table(e).ok_or("geometry table")?;
    let n = le32(&table, 0).filter(|n| *n >= 0).ok_or("geometry table")? as usize;
    let ch = le32(&table, 4).filter(|n| *n >= 0).ok_or("geometry table")? as usize;
    if table.len() < 8 + 4 * (n + ch) {
        return Err("geometry table size".into());
    }
    let size = |i: usize| le32(&table, 8 + 4 * i).unwrap_or(0).max(0) as usize;
    let mut chunks = Vec::with_capacity(ch);
    let mut p = e.a.max(0) as usize;
    for i in 0..ch {
        chunks.push(raw.get(p..p + size(i)).ok_or("geometry is cut off")?);
        p += size(i);
    }
    let lens: Vec<usize> = (0..n).map(|i| size(ch + i)).collect();
    let data = unpack(&chunks, lens.iter().sum())?;

    let mut starts = Vec::with_capacity(n);
    let mut at = 0usize;
    for l in &lens {
        starts.push(at);
        at += l;
    }
    if at > data.len() {
        return Err("geometry is shorter than its table".into());
    }
    Ok((data, starts, lens))
}

/// The records, how many are point clouds, texts and unreadable.
pub fn read(c: &Container, e: &Entry) -> Result<(Geos, usize, usize, usize), String> {
    let (data, starts, lens) = records(c, e)?;
    let n = starts.len();
    // one way of packing holds for the whole file; it is not written down, so find the one that fits
    let version = c.version;
    let ways = [How { bits: 16, plain: false, version }, How { bits: 8, plain: false, version }, How { bits: 16, plain: true, version }];
    let mut s = Scratch::default();
    let mut best = (0, ways[0]);
    let mut all = |how: &How, strict: bool| -> (Geos, usize, usize) {
        let mut g = Geos::default();
        let mut bad = 0;
        for i in 0..n {
            let (v, ix) = (g.pos.len(), g.idx.len());
            match decode(&data[starts[i]..starts[i] + lens[i]], how, &mut g, &mut s) {
                Some(r) => g.recs.push(r),
                None if strict => return (g, i, 1),
                None => {
                    bad += 1;
                    g.pos.truncate(v);
                    g.nrm.truncate(v);
                    g.idx.truncate(ix);
                    g.recs.push(nothing(&g));
                }
            }
        }
        (g, n, bad)
    };
    let mut found = None;
    for h in &ways {
        let (g, read, bad) = all(h, true);
        if bad == 0 {
            found = Some((g, 0));
            break;
        }
        if read > best.0 {
            best = (read, *h);
        }
    }
    // no way fits every record: take the one that got furthest and leave out what it can't read
    let (mut g, bad) = found.unwrap_or_else(|| {
        let (g, _, bad) = all(&best.1, false);
        (g, bad)
    });
    let class = |c: i32| starts.iter().filter(|s| le32(&data, **s + 4) == Some(c)).count();
    g.pos.shrink_to_fit();
    g.nrm.shrink_to_fit();
    g.idx.shrink_to_fit();
    Ok((g, class(181), class(103), bad))
}

/// The packed chunks one behind the other, unpacked.
fn unpack(chunks: &[&[u8]], total: usize) -> Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity(total.min(1 << 30));
    #[cfg(not(target_arch = "wasm32"))]
    {
        // chunks are independent: several at a time
        let many = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).clamp(1, 8);
        if chunks.len() > 4 && many > 1 {
            let next = std::sync::atomic::AtomicUsize::new(0);
            let done: std::sync::Mutex<Vec<(usize, Option<Vec<u8>>)>> = Default::default();
            std::thread::scope(|s| {
                for _ in 0..many {
                    s.spawn(|| loop {
                        let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        let Some(c) = chunks.get(i) else { break };
                        let r = inflate(c).map(|r| r.0);
                        if let Ok(mut d) = done.lock() {
                            d.push((i, r));
                        }
                    });
                }
            });
            let mut parts = done.into_inner().map_err(|_| "geometry")?;
            parts.sort_by_key(|p| p.0);
            for (i, p) in parts {
                out.extend(p.ok_or_else(|| format!("geometry chunk {i}"))?);
            }
            return Ok(out);
        }
    }
    for (i, c) in chunks.iter().enumerate() {
        let (d, _) = inflate(c).ok_or_else(|| format!("geometry chunk {i}"))?;
        out.extend(d);
    }
    Ok(out)
}

fn nothing(g: &Geos) -> Rec {
    Rec { kind: RecKind::None, v0: g.pos.len() as u32, vn: 0, i0: g.idx.len() as u32, ino: 0, lo: [0.0; 3], hi: [0.0; 3], rgba: None }
}

/// Lists used again for every record.
#[derive(Default)]
struct Scratch {
    pts: Vec<[f32; 3]>,
    map: Vec<i32>,
    dirs: Vec<[i8; 3]>,
    vals: Vec<u32>,
    lens: Vec<u32>,
    corners: Vec<i32>,
}

struct Cur<'a> {
    d: &'a [u8],
    p: usize,
}

impl<'a> Cur<'a> {
    fn i32(&mut self) -> Option<i32> {
        let v = le32(self.d, self.p)?;
        self.p += 4;
        Some(v)
    }
    fn f32(&mut self) -> Option<f32> {
        Some(f32::from_bits(self.i32()? as u32)).filter(|v| v.is_finite())
    }
    fn v3(&mut self) -> Option<[f32; 3]> {
        Some([self.f32()?, self.f32()?, self.f32()?])
    }
    fn u8(&mut self) -> Option<u8> {
        let v = *self.d.get(self.p)?;
        self.p += 1;
        Some(v)
    }
    fn is(&mut self, want: i32) -> Option<()> {
        (self.i32()? == want).then_some(())
    }
    fn skip(&mut self, n: usize) -> Option<&'a [u8]> {
        let b = self.d.get(self.p..self.p.checked_add(n)?)?;
        self.p += n;
        Some(b)
    }
    fn pad(&mut self, to: usize) -> Option<()> {
        while self.p % to != 0 {
            (self.u8()? == 0).then_some(())?;
        }
        Some(())
    }
    fn end(&mut self) -> Option<()> {
        self.pad(4)?;
        let rest = self.d.len().checked_sub(self.p)?;
        if rest > 0 && rest <= 4 {
            self.pad(8)?;
        }
        (self.p == self.d.len()).then_some(())
    }

    /// `n` numbers of `w` bits, the highest bit first, in whole words.
    fn packed(&mut self, n: usize, w: u32, out: &mut Vec<u32>) -> Option<()> {
        out.clear();
        let words = (n as u64 * w as u64).div_ceil(32) as usize;
        let b = self.skip(words.checked_mul(4)?)?;
        let word = |i: usize| b.get(4 * i..4 * i + 4).map(|x| u32::from_le_bytes([x[0], x[1], x[2], x[3]])).unwrap_or(0);
        let mut bit = 0u64;
        let mask = if w >= 32 { u32::MAX } else { (1u32 << w) - 1 };
        out.reserve(n);
        for _ in 0..n {
            if w == 0 {
                out.push(0);
                continue;
            }
            let (i, s) = ((bit >> 5) as usize, (bit & 31) as u32);
            let window = ((word(i) as u64) << 32) | word(i + 1) as u64;
            out.push((window >> (64 - s - w)) as u32 & mask);
            bit += w as u64;
        }
        // what is left of the last word is empty
        let used = (n as u64 * w as u64 % 32) as u32;
        if used != 0 && word(words - 1) & (u32::MAX >> used) != 0 {
            return None;
        }
        Some(())
    }

    /// A list of `n` numbers below `fresh`, written as runs and repeats. Codes for the six
    /// main directions come out as -1 to -6.
    fn tokens(&mut self, n: usize, fresh: usize, axes: bool, v: &mut Vec<i32>) -> Option<()> {
        v.clear();
        if n > 64 * (self.d.len() - self.p) {
            return None;
        }
        v.reserve(n);
        let mut next = 0i32;
        while v.len() < n {
            let b = self.u8()?;
            match b {
                0..=0x3F => {
                    for _ in 0..=b {
                        v.push(next);
                        next += 1;
                    }
                }
                0x40..=0x7F => {
                    let d = (b - 0x40) as usize;
                    v.push(*v.get(v.len().checked_sub(d).filter(|_| d > 0)?)?);
                }
                0x80..=0xBF => {
                    let last = *v.last()?;
                    v.resize(v.len() + (b - 0x7F) as usize, last);
                }
                0xD0..=0xD5 if axes => v.push(0xCF - b as i32),
                0xE0..=0xEF => {
                    let d = ((b as usize & 15) << 8) | self.u8()? as usize;
                    v.push(*v.get(v.len().checked_sub(d).filter(|_| d > 0)?)?);
                }
                0xF0 => {
                    let k = ((self.u8()? as i32) << 8) | self.u8()? as i32;
                    if !(k < next || (next == 0 && (k as usize) < fresh)) {
                        return None;
                    }
                    v.push(k);
                }
                _ => return None,
            }
        }
        (v.len() == n && (next as usize == fresh || next == 0)).then_some(())?;
        self.pad(4)
    }

    /// Whole numbers written plainly: two bytes each since version 75, four before.
    fn plain(&mut self, n: usize, version: i32, out: &mut Vec<u32>) -> Option<()> {
        out.clear();
        if version == 0 || version >= 75 {
            let b = self.skip(n.checked_mul(2)?)?;
            out.extend(b.chunks_exact(2).map(|x| u16::from_le_bytes([x[0], x[1]]) as u32));
        } else {
            let b = self.skip(n.checked_mul(4)?)?;
            out.extend(b.chunks_exact(4).map(|x| u32::from_le_bytes([x[0], x[1], x[2], x[3]])));
        }
        self.pad(4)
    }
}

const AXES: [[i8; 3]; 6] = [[127, 0, 0], [-127, 0, 0], [0, 127, 0], [0, -127, 0], [0, 0, 127], [0, 0, -127]];

/// A direction 127 long.
fn direction(x: f32, y: f32, z: f32) -> [i8; 3] {
    let n = (x * x + y * y + z * z).sqrt();
    if n < 1e-9 {
        return [0; 3];
    }
    let f = |v: f32| (v / n * 127.0).round() as i8;
    [f(x), f(y), f(z)]
}

fn decode(d: &[u8], how: &How, g: &mut Geos, s: &mut Scratch) -> Option<Rec> {
    let mut c = Cur { d, p: 0 };
    c.is(100)?;
    let class = c.i32()?;
    match class {
        94..=96 => {}
        103 => return text(&mut c, g),
        104 | 105 => return round(&mut c, g, class == 105),
        181 => return Some(nothing(g)),
        _ => return None,
    }
    let (v0, i0) = (g.pos.len(), g.idx.len());
    c.is(101)?;
    c.is(60)?;
    let first = c.i32()?;
    let n;
    s.pts.clear();
    if first < 0 && !how.plain {
        n = first.checked_neg()? as usize;
        coarse_points(&mut c, n, s)?;
    } else {
        n = usize::try_from(first).ok().filter(|n| *n > 0)?;
        let m = if how.plain {
            n
        } else {
            let floats = usize::try_from(c.i32()?).ok()?;
            (floats % 3 == 0 && floats > 0).then_some(floats / 3)?
        };
        (m <= n && n <= d.len()).then_some(())?;
        let b = c.skip(m.checked_mul(12)?)?;
        for p in b.chunks_exact(12) {
            let f = |k: usize| f32::from_le_bytes([p[k], p[k + 1], p[k + 2], p[k + 3]]);
            let v = [f(0), f(4), f(8)];
            v.iter().all(|x| x.is_finite()).then_some(())?;
            s.pts.push(v);
        }
        if m == n {
            s.map.clear();
        } else {
            c.tokens(n, m, false, &mut s.map)?;
        }
    }
    let mut lo = [f32::MAX; 3];
    let mut hi = [f32::MIN; 3];
    for p in &s.pts {
        for k in 0..3 {
            lo[k] = lo[k].min(p[k]);
            hi[k] = hi[k].max(p[k]);
        }
    }
    let mut id = 102;
    let mut slot = |c: &mut Cur| -> Option<bool> {
        let v = c.i32()?;
        if v == 0 {
            return Some(false);
        }
        id += 1;
        (v == id - 1).then_some(true)
    };

    // pictures on surfaces are not shown: step over their places
    let uv = slot(&mut c)?;
    if uv {
        c.is(61)?;
        let k = c.i32()?;
        if how.plain {
            (k == n as i32).then_some(())?;
            c.skip(n.checked_mul(8)?)?;
        } else if k == n as i32 {
            let f = usize::try_from(c.i32()?).ok().filter(|f| *f > 0 && f % 2 == 0)?;
            c.skip(f.checked_mul(4)?)?;
            if f / 2 != n {
                c.tokens(n, f / 2, false, &mut s.corners)?;
            }
        } else if k == -(n as i32) {
            c.skip(16)?;
            let w = c.i32()?;
            let (bu, bv) = ((w & 255) as u32, ((w >> 8) & 255) as u32);
            (w >> 16 == 0).then_some(())?;
            let m = usize::try_from(c.i32()?).ok().filter(|m| (1..=n).contains(m))?;
            let words = (m as u64 * (bu + bv) as u64).div_ceil(32) as usize;
            c.skip(words.checked_mul(4)?)?;
            if m != n {
                c.tokens(n, m, false, &mut s.corners)?;
            }
        } else {
            return None;
        }
    }

    // directions of the surface
    s.dirs.clear();
    let has_dirs = slot(&mut c)?;
    if has_dirs {
        let kind = c.i32()?;
        if how.plain {
            c.is(n as i32)?;
            match kind {
                100 => {
                    let b = c.skip(n.checked_mul(6)?)?;
                    s.dirs.extend(b.chunks_exact(6).map(|x| {
                        let f = |k: usize| i16::from_le_bytes([x[k], x[k + 1]]) as f32;
                        direction(f(0), f(2), f(4))
                    }));
                }
                59 => {
                    let b = c.skip(n.checked_mul(12)?)?;
                    s.dirs.extend(b.chunks_exact(12).map(|x| {
                        let f = |k: usize| f32::from_le_bytes([x[k], x[k + 1], x[k + 2], x[k + 3]]);
                        direction(f(0), f(4), f(8))
                    }));
                }
                _ => return None,
            }
            c.pad(4)?;
        } else {
            (kind == 100).then_some(())?;
            c.is(-(n as i32))?;
            let m = usize::try_from(c.i32()?).ok()?;
            c.packed(m.checked_mul(3)?, how.bits, &mut s.vals)?;
            let half = 1i64 << (how.bits - 1);
            let f = |v: u32| {
                let v = v as i64;
                (if v >= half { v - 2 * half } else { v }) as f32
            };
            let palette: Vec<[i8; 3]> = s.vals.chunks_exact(3).map(|x| direction(f(x[0]), f(x[1]), f(x[2]))).collect();
            if m == n {
                s.dirs = palette;
            } else {
                c.tokens(n, m, true, &mut s.corners)?;
                for k in &s.corners {
                    s.dirs.push(if *k >= 0 { *palette.get(*k as usize)? } else { AXES[(-*k - 1) as usize] });
                }
            }
        }
    }

    // colours of single corners; only the first one of a line is used
    let mut rgba = None;
    if slot(&mut c)? {
        c.is(58)?;
        if how.plain {
            c.i32()?;
            c.is(n as i32)?;
            let b = c.skip(n.checked_mul(4)?)?;
            rgba = b.get(..4).map(|x| [x[0], x[1], x[2], x[3]]);
        } else {
            c.is(5634)?;
            c.is(-(n as i32))?;
            let m = usize::try_from(c.i32()?).ok().filter(|m| *m > 0)?;
            let b = c.skip(m.checked_mul(4)?)?;
            let at = |k: usize| b.get(4 * k..4 * k + 4).map(|x| [x[3], x[2], x[1], x[0]]);
            rgba = at(0);
            if m != n {
                c.tokens(n, m, false, &mut s.corners)?;
                rgba = at(*s.corners.first()? as usize);
            }
        }
    }

    // corners go out one by one, so that each has its own direction
    let turned = has_dirs && s.dirs.len() == n;
    for i in 0..n {
        let p = if s.map.is_empty() { *s.pts.get(i)? } else { *s.pts.get(s.map[i] as usize)? };
        g.pos.push(p);
        g.nrm.push(if turned { s.dirs[i] } else { [0; 3] });
    }
    let kind = match class {
        94 => RecKind::Tri, // has_dirs == false인 경우 nrm에 [0; 3] 유지 (raster.rs:462에서 면 법선 자동 계산)
        95 => {
            (!uv).then_some(())?;
            RecKind::Line
        }
        _ => RecKind::Point,
    };
    if kind == RecKind::Point {
        (!uv && !has_dirs).then_some(())?;
        if !how.plain || how.version == 0 || how.version >= 14 {
            matches!(c.i32()?, 0 | 1).then_some(())?;
        }
    } else {
        let m = usize::try_from(c.i32()?).ok().filter(|m| *m > 0)?;
        if how.plain {
            c.plain(m, how.version, &mut s.lens)?;
        } else {
            let bits = c.i32()?;
            (1..=31).contains(&bits).then_some(())?;
            c.is(m as i32)?;
            c.packed(m, bits as u32, &mut s.lens)?;
        }
        let sum: u64 = s.lens.iter().map(|l| *l as u64).sum();
        let least = if kind == RecKind::Line { 2 } else { 3 };
        s.lens.iter().all(|l| *l >= least).then_some(())?;
        if kind == RecKind::Line {
            (sum == n as u64).then_some(())?;
            let mut at = 0u32;
            for l in &s.lens {
                for k in at..at + l - 1 {
                    g.idx.extend([k, k + 1]);
                }
                at += l;
            }
        } else {
            let k = if how.plain && how.version != 0 && how.version < 20 { 0 } else { usize::try_from(c.i32()?).ok()? };
            s.corners.clear();
            if k > 0 {
                if how.plain {
                    c.plain(k, how.version, &mut s.vals)?;
                    s.vals.iter().all(|v| (*v as usize) < n).then_some(())?;
                    s.corners.extend(s.vals.iter().map(|v| *v as i32));
                } else {
                    (k >= n && k <= d.len()).then_some(())?;
                    c.tokens(k, n, false, &mut s.corners)?;
                }
            }
            (sum == if k == 0 { n as u64 } else { k as u64 }).then_some(())?;
            let mut at = 0usize;
            let corner = |i: usize| if k == 0 { i as u32 } else { s.corners[i] as u32 };
            for l in &s.lens {
                for i in 0..*l as usize - 2 {
                    let (a, b, e) = (corner(at + i), corner(at + i + 1), corner(at + i + 2));
                    // every second triangle of a strip turns the other way
                    g.idx.extend(if i % 2 == 0 { [a, b, e] } else { [b, a, e] });
                }
                at += *l as usize;
            }
        }
    }
    c.end()?;
    Some(Rec { kind, v0: v0 as u32, vn: n as u32, i0: i0 as u32, ino: (g.idx.len() - i0) as u32, lo, hi, rgba: if kind == RecKind::Tri { None } else { rgba } })
}

/// Points rounded to steps inside a box.
fn coarse_points(c: &mut Cur, n: usize, s: &mut Scratch) -> Option<()> {
    (n <= c.d.len()).then_some(())?;
    let precision = c.f32()?;
    (precision > 0.0).then_some(())?;
    let (lo, hi) = (c.v3()?, c.v3()?);
    let w = [c.u8()? as u32, c.u8()? as u32, c.u8()? as u32];
    w.iter().all(|w| *w <= 32).then_some(())?;
    c.pad(4)?;
    let m = usize::try_from(c.i32()?).ok().filter(|m| (1..=n).contains(m))?;
    let mut step = [0f32; 3];
    for k in 0..3 {
        let e = hi[k] - lo[k];
        (e >= 0.0).then_some(())?;
        step[k] = match w[k] {
            0 => 0.0,
            1 => e,
            _ if e == 0.0 => 0.0,
            _ => e / (e / precision).trunc().max(1.0),
        };
    }
    let words = (m as u64 * (w[0] + w[1] + w[2]) as u64).div_ceil(32) as usize;
    let b = c.skip(words.checked_mul(4)?)?;
    let word = |i: usize| b.get(4 * i..4 * i + 4).map(|x| u32::from_le_bytes([x[0], x[1], x[2], x[3]])).unwrap_or(0);
    let mut bit = 0u64;
    for _ in 0..m {
        let mut p = lo;
        for k in 0..3 {
            if w[k] > 0 {
                let (i, sh) = ((bit >> 5) as usize, (bit & 31) as u32);
                let window = ((word(i) as u64) << 32) | word(i + 1) as u64;
                let q = (window >> (64 - sh - w[k])) & ((1u64 << w[k]) - 1);
                p[k] = lo[k] + q as f32 * step[k];
                bit += w[k] as u64;
            }
        }
        s.pts.push(p);
    }
    if m == n {
        s.map.clear();
        Some(())
    } else {
        c.tokens(n, m, false, &mut s.map)
    }
}

/// Writing in the model: only its box is known, the letters are not in the file.
fn text(c: &mut Cur, g: &Geos) -> Option<Rec> {
    let n = usize::try_from(c.i32()?).ok()?;
    c.skip(n)?;
    c.pad(4)?;
    c.v3()?;
    c.v3()?;
    let (lo, hi) = (c.v3()?, c.v3()?);
    c.i32()?;
    c.end()?;
    Some(Rec { lo, hi, ..nothing(g) })
}

/// A disc or the side of a cylinder, given by its axis and radius.
fn round(c: &mut Cur, g: &mut Geos, side: bool) -> Option<Rec> {
    let flags = c.i32()?;
    let a = c.v3()?;
    let b = if side { c.v3()? } else { a };
    let (u, v) = (c.v3()?, c.v3()?);
    let r = c.f32()?;
    c.end()?;
    if flags == 0 || r <= 0.0 {
        return Some(Rec { lo: a, hi: a, ..nothing(g) });
    }
    const N: u32 = 32;
    let cross = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
    // turn around the axis from a to b
    let along: f32 = (0..3).map(|k| cross[k] * (b[k] - a[k])).sum();
    let sign = if side && along < 0.0 { -1.0 } else { 1.0 };
    let (v0, i0) = (g.pos.len() as u32, g.idx.len() as u32);
    let mut lo = [f32::MAX; 3];
    let mut hi = [f32::MIN; 3];
    let mut put = |g: &mut Geos, p: [f32; 3], n: [i8; 3]| {
        for k in 0..3 {
            lo[k] = lo[k].min(p[k]);
            hi[k] = hi[k].max(p[k]);
        }
        g.pos.push(p);
        g.nrm.push(n);
    };
    let flat = direction(cross[0], cross[1], cross[2]);
    for end in [a, b].iter().take(if side { 2 } else { 1 }) {
        for i in 0..N {
            let (sn, cs) = (std::f32::consts::TAU * i as f32 / N as f32).sin_cos();
            let d: Vec<f32> = (0..3).map(|k| u[k] * cs + v[k] * sn * sign).collect();
            put(g, [end[0] + d[0] * r, end[1] + d[1] * r, end[2] + d[2] * r], if side { direction(d[0], d[1], d[2]) } else { flat });
        }
    }
    if !side {
        put(g, a, flat);
    }
    for i in 0..N {
        let j = (i + 1) % N;
        if side {
            g.idx.extend([i, j, i + N, j, j + N, i + N]);
        } else {
            g.idx.extend([N, i, j]);
        }
    }
    Some(Rec { kind: RecKind::Tri, v0, vn: g.pos.len() as u32 - v0, i0, ino: g.idx.len() as u32 - i0, lo, hi, rgba: None })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Wrong bytes inside a record must not get further than the record.
    #[test]
    #[ignore = "needs NWD_FILES"]
    fn damaged_records_do_not_crash() {
        // 4C W6: the same list reading as nwd::check (fails and says why when NWD_FILES is
        // given but cannot be used)
        let files = super::super::check::read_nwd_list();
        let mut seed = 0x9E37_79B9_7F4A_7C15u64;
        let mut rnd = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        let (mut ok, mut bad) = (0, 0);
        let mut s = Scratch::default();
        let mut with_geometry = 0;
        for (_, path) in &files {
            let d = super::super::check::read_file(path);
            let Ok(c) = super::super::container::open(&d) else { continue };
            let Some((data, starts, lens)) = c.entry(&["LcOpNwdGeometry"]).and_then(|e| records(&c, e).ok()) else { continue };
            with_geometry += 1;
            let few = starts.len().div_ceil(400);
            for i in (0..starts.len()).step_by(few) {
                let whole = &data[starts[i]..starts[i] + lens[i]];
                for how in [How { bits: 16, plain: false, version: c.version }, How { bits: 8, plain: false, version: c.version }, How { bits: 16, plain: true, version: c.version }] {
                    for _ in 0..12 {
                        let mut r = whole.to_vec();
                        for _ in 0..1 + rnd() % 3 {
                            // most of the numbers that steer the reading stand at the start
                            let reach = if rnd() % 2 == 0 { r.len().min(96) } else { r.len() };
                            if reach > 0 {
                                r[(rnd() % reach as u64) as usize] = rnd() as u8;
                            }
                        }
                        let mut g = Geos::default();
                        match decode(&r, &how, &mut g, &mut s) {
                            Some(x) => {
                                assert!(g.index(&x).iter().all(|k| *k < x.vn));
                                assert_eq!((g.verts(&x).len(), g.normals(&x).len()), (x.vn as usize, x.vn as usize));
                                ok += 1;
                            }
                            None => bad += 1,
                        }
                    }
                }
            }
        }
        println!("{} files opened, {with_geometry} with geometry records: {ok} read, {bad} refused", files.len());
    }

    #[test]
    fn runs_and_repeats_unfold() {
        // run of 3, repeat the last twice, copy the one 5 back, literal 1, run of 1
        let d = [0x02, 0x81, 0x45, 0xF0, 0, 1, 0x00, 0];
        let mut c = Cur { d: &d, p: 0 };
        let mut v = vec![];
        c.tokens(8, 4, false, &mut v).unwrap();
        assert_eq!(v, [0, 1, 2, 2, 2, 0, 1, 3]);
        // a number that was not introduced yet is a mistake, and so is a cut-off list
        assert!(Cur { d: &[0xF0, 0, 9, 0], p: 0 }.tokens(1, 1, false, &mut v).is_none());
        assert!(Cur { d: &[0x00], p: 0 }.tokens(5, 5, false, &mut v).is_none());
    }

    #[test]
    fn packed_numbers_cross_words() {
        // 5 numbers of 7 bits: 1, 2, 3, 4, 127 → 35 bits, two words
        let mut bits = String::new();
        for v in [1u32, 2, 3, 4, 127] {
            bits += &format!("{v:07b}");
        }
        while bits.len() < 64 {
            bits.push('0');
        }
        let mut d = vec![];
        for w in 0..2 {
            d.extend(u32::from_str_radix(&bits[32 * w..32 * w + 32], 2).unwrap().to_le_bytes());
        }
        let mut out = vec![];
        Cur { d: &d, p: 0 }.packed(5, 7, &mut out).unwrap();
        assert_eq!(out, [1, 2, 3, 4, 127]);
    }

    #[test]
    fn a_cylinder_has_64_triangles() {
        let mut d = vec![];
        for v in [100i32, 105, 0x0003_0003] {
            d.extend(v.to_le_bytes());
        }
        for v in [0.0f32, 0.0, 0.0, 0.0, 0.0, 5.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 2.0] {
            d.extend(v.to_le_bytes());
        }
        let mut g = Geos::default();
        let how = How { bits: 16, plain: false, version: 448 };
        let r = decode(&d, &how, &mut g, &mut Scratch::default()).unwrap();
        assert_eq!((r.kind, r.tri_count(), r.vn), (RecKind::Tri, 64, 64));
        assert_eq!((r.lo, r.hi), ([-2.0, -2.0, 0.0], [2.0, 2.0, 5.0]));
    }

    #[test]
    fn cur_end_accepts_4byte_alignment_and_rejects_nonzero_tail() {
        // len % 8 == 4, aligned at p == 4
        assert!(Cur { d: &[1, 2, 3, 4], p: 4 }.end().is_some());
        // len % 8 == 0, 4 zero padding bytes after p == 4
        assert!(Cur { d: &[1, 2, 3, 4, 0, 0, 0, 0], p: 4 }.end().is_some());
        // non-zero byte in tail padding must be rejected
        assert!(Cur { d: &[1, 2, 3, 4, 0, 0, 1, 0], p: 4 }.end().is_none());
        // more than 4 trailing bytes (even zeros) must be rejected
        assert!(Cur { d: &[1, 2, 3, 4, 0, 0, 0, 0, 0, 0, 0, 0], p: 4 }.end().is_none());
    }

    #[test]
    fn rec_kind_line_and_point_helpers() {
        let line = Rec {
            kind: RecKind::Line,
            v0: 0,
            vn: 4,
            i0: 0,
            ino: 4,
            lo: [0.0; 3],
            hi: [1.0; 3],
            rgba: None,
        };
        assert_eq!(line.tri_count(), 0);
        assert_eq!(line.seg_count(), 2);

        let pt = Rec {
            kind: RecKind::Point,
            v0: 0,
            vn: 5,
            i0: 0,
            ino: 0,
            lo: [0.0; 3],
            hi: [1.0; 3],
            rgba: None,
        };
        assert_eq!(pt.tri_count(), 0);
        assert_eq!(pt.seg_count(), 0);
    }
}
