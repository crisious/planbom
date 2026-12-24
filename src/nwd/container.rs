//! The outer layer of a Navisworks file: text header lines, compressed pieces, and at the
//! end a directory that names every piece.

use super::NwErr;
use flate2::{Decompress, FlushDecompress, Status};

pub const MARK: &[u8] = b"#LcUStream";

/// One piece may not grow beyond this when unpacked (a damaged file could ask for anything).
#[cfg(not(target_arch = "wasm32"))]
const MOST: usize = 2_000_000_000;
#[cfg(target_arch = "wasm32")]
const MOST: usize = 700_000_000;

pub struct Entry {
    /// The part after the last backslash
    pub name: String,
    pub flags: i32,
    pub off: usize,
    pub len: usize,
    pub a: i32,
    pub b: i32,
}

pub struct Container<'a> {
    pub d: &'a [u8],
    pub version: i32,
    pub dir: Vec<Entry>,
}

pub fn le32(d: &[u8], at: usize) -> Option<i32> {
    Some(i32::from_le_bytes(d.get(at..at.checked_add(4)?)?.try_into().ok()?))
}

pub fn le64(d: &[u8], at: usize) -> Option<i64> {
    Some(i64::from_le_bytes(d.get(at..at.checked_add(8)?)?.try_into().ok()?))
}

/// Unpack the zlib stream at the start of `d`: the data and how many bytes it took.
pub fn inflate(d: &[u8]) -> Option<(Vec<u8>, usize)> {
    let mut z = Decompress::new(true);
    let mut out: Vec<u8> = Vec::with_capacity((d.len().min(1 << 20) * 3).max(4096));
    loop {
        if out.len() == out.capacity() {
            if out.len() >= MOST {
                return None;
            }
            out.reserve(out.len());
        }
        let (i0, o0) = (z.total_in(), z.total_out());
        let st = z.decompress_vec(d.get(i0 as usize..)?, &mut out, FlushDecompress::None).ok()?;
        if st == Status::StreamEnd {
            return Some((out, z.total_in() as usize));
        }
        if z.total_in() == i0 && z.total_out() == o0 && out.len() < out.capacity() {
            return None; // no progress: the data ends too early
        }
    }
}

/// The end of the text line that starts at `at` (after its newline).
fn line_end(d: &[u8], at: usize) -> Option<usize> {
    let rest = d.get(at..(at + 400).min(d.len()))?;
    rest.iter().position(|b| *b == b'\n').map(|n| at + n + 1)
}

fn version_of(line: &[u8]) -> Option<i32> {
    let s = String::from_utf8_lossy(line);
    let at = s.find("navisworks:")? + 11;
    let digits: String = s[at..].chars().take_while(|c| c.is_ascii_digit()).collect();
    digits.parse().ok()
}

pub fn open(d: &[u8]) -> Result<Container<'_>, NwErr> {
    if !d.starts_with(MARK) {
        return Err(NwErr::NotNw);
    }
    let head = line_end(d, 0).ok_or(NwErr::NotNw)?;
    // the last thing in the file: where the directory's own header line is, and a copy of the first line
    let mut dir_at = None;
    if d.len() > 2 * head + 8 && d.ends_with(&d[..head]) {
        let at = le64(d, d.len() - head - 8).unwrap_or(-1);
        if at > 0 && (at as usize) < d.len() && d[at as usize..].starts_with(MARK) {
            dir_at = Some(at as usize);
        }
    }
    let mut version = version_of(&d[..head]);
    let mut dir = vec![];
    // otherwise look for it from the end
    let tries: Vec<usize> = match dir_at {
        Some(a) => vec![a],
        None => {
            let mut v: Vec<usize> = (1..d.len().saturating_sub(MARK.len())).filter(|&i| d[i] == b'#' && d[i..].starts_with(MARK)).collect();
            v.reverse();
            v.truncate(8);
            v
        }
    };
    for at in tries {
        let Some(end) = line_end(d, at) else { continue };
        version = version.or(version_of(&d[at..end]));
        // a few zero bytes may stand before the packed directory
        let mut p = end;
        while p < d.len() && d[p] == 0 && p < end + 16 {
            p += 1;
        }
        if let Some((data, _)) = d.get(p..).and_then(inflate) {
            if let Some(e) = directory(&data, d.len()) {
                dir = e;
                break;
            }
        }
    }
    let version = version.unwrap_or(0);
    if dir.is_empty() {
        return Err(if (1..300).contains(&version) { NwErr::Old(version) } else { NwErr::Broken("directory".into()) });
    }
    let has = |n: &str| dir.iter().any(|e| e.name == n);
    if !has("LcOpNwdGeometry") && !has("LcOpNwdFragments") {
        return Err(if has("LcOpNwfSceneSet") || !has("LcOpNwdLogicalHierarchy") { NwErr::Set } else { NwErr::Empty });
    }
    Ok(Container { d, version, dir })
}

fn directory(d: &[u8], file: usize) -> Option<Vec<Entry>> {
    if le32(d, 0)? != -1 {
        return None;
    }
    let n = le32(d, 4)?;
    if n <= 0 || n as usize > d.len() / 32 {
        return None;
    }
    let mut p = 8;
    let mut out = vec![];
    for _ in 0..n {
        let len = usize::try_from(le32(d, p)?).ok()?;
        p += 4;
        let name = d.get(p..p.checked_add(len)?)?;
        let name = String::from_utf8_lossy(name).to_string();
        p += len.div_ceil(4) * 4;
        let flags = le32(d, p)?;
        p += 4;
        p = p.div_ceil(8) * 8;
        let (off, size) = (usize::try_from(le64(d, p)?).ok()?, usize::try_from(le64(d, p + 8)?).ok()?);
        let (a, b) = (le32(d, p + 16)?, le32(d, p + 20)?);
        p += 24;
        if off.checked_add(size)? > file {
            return None;
        }
        out.push(Entry { name: name.rsplit('\\').next().unwrap_or("").to_string(), flags, off, len: size, a, b });
    }
    Some(out)
}

impl<'a> Container<'a> {
    /// The first piece with one of these names.
    pub fn entry(&self, names: &[&str]) -> Option<&Entry> {
        names.iter().find_map(|n| self.dir.iter().find(|e| e.name == *n))
    }

    pub fn raw(&self, e: &Entry) -> &'a [u8] {
        self.d.get(e.off..e.off + e.len).unwrap_or(&[])
    }

    /// A piece that is one packed stream.
    pub fn single(&self, e: &Entry) -> Option<Vec<u8>> {
        if e.flags & 2 != 0 {
            return Some(self.raw(e).to_vec());
        }
        inflate(self.raw(e).get(if e.b != 0 { e.a.max(0) as usize } else { 0 }..)?).map(|r| r.0)
    }

    /// The table at the end of a piece made of several streams.
    pub fn table(&self, e: &Entry) -> Option<Vec<u8>> {
        let raw = self.raw(e);
        let b = usize::try_from(e.b).ok().filter(|b| *b > 0)?;
        inflate(raw.get(raw.len().checked_sub(b)?..)?).map(|r| r.0)
    }

    /// Every stream of such a piece, without the table at the end.
    pub fn streams(&self, e: &Entry) -> Vec<Vec<u8>> {
        let raw = self.raw(e);
        let end = raw.len().saturating_sub(e.b.max(0) as usize);
        let mut p = e.a.max(0) as usize;
        let mut out = vec![];
        while p < end {
            let Some((data, used)) = raw.get(p..end).and_then(inflate) else { break };
            out.push(data);
            p += used.max(1);
        }
        out
    }
}
