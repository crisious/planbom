//! The model tree: files, layers, groups and items with what hangs on them.

use super::container::{le32, le64};
use super::object::{Attrs, Ptr, Rd, Res, Val};
use super::{Book, Node, Source, NONE};

/// A node as stored. One that is used in several places is stored once.
struct Stored {
    tag: u8,
    flags: i32,
    elem: u32,
    name: u32,
    kind: u32,
    mat: u32,
    tabs: (u32, u32),
    kids: (u32, u32),
    /// Nodes in it, itself included, counted for every place it is used
    size: u64,
    height: u32,
}

pub struct Tree {
    stored: Vec<Stored>,
    kid_refs: Vec<u32>,
    pub tab_refs: Vec<u32>,
    top: Vec<u32>,
    parts: Vec<(u32, Source)>,
    /// Why reading stopped before the end
    pub err: Option<String>,
}

const MAX_NODES: u64 = 6_000_000;
const MAX_DEPTH: usize = 160;

/// What follows a node, needed to tell a short file trailer from a long one.
#[derive(Clone, Copy, PartialEq)]
enum After {
    End,
    Node,
    Trailer,
}

struct Parser<'a, 'b> {
    r: Rd<'a>,
    a: Attrs<'b>,
    t: Tree,
    /// What the empty places in the tree take, in order
    roots: Vec<Val>,
    root: usize,
    depth: usize,
    /// The tree itself can't be read any further (a mistake in its properties alone is no reason)
    stopped: bool,
}

pub fn read(book: &mut Book, d: &[u8], props: &[Vec<u8>], shared: usize) -> Tree {
    let mut r = Rd::new(d, "tree");
    let mut a = Attrs { book, shared, depth: 0 };
    let mut err = None;
    // how many roots each property stream has; files without such streams may leave this out
    let mut counts = vec![];
    if !(props.is_empty() && le32(d, 0) == Some(100) && le32(d, 4).is_some_and(|n| n > 0) && le32(d, 8) == Some(101)) {
        let k = r.i32().unwrap_or(0).max(0) as usize;
        for _ in 0..k.min(d.len() / 4) {
            counts.push(r.i32().unwrap_or(0).max(0) as usize);
        }
    }
    let mut roots = vec![];
    for (i, n) in counts.iter().enumerate() {
        let stop = roots.len() + n.min(&(d.len() * 4));
        if let Some(s) = props.get(i) {
            let mut p = Rd::new(s, "properties");
            while roots.len() < stop {
                match one_root(&mut a, &mut p) {
                    Ok(v) => roots.push(v),
                    Err(e) => {
                        err.get_or_insert(e);
                        break;
                    }
                }
            }
        }
        roots.resize(stop, Val::Skip);
    }
    let t = Tree { stored: vec![], kid_refs: vec![], tab_refs: vec![], top: vec![], parts: vec![], err };
    let mut p = Parser { r, a, t, roots, root: 0, depth: 0, stopped: false };
    // the root of everything has a number but nothing else
    let id = p.r.next_id();
    match p.r.i32() {
        Ok(v) if v == id => {}
        _ => {
            let e = p.r.fail::<()>("root").unwrap_err();
            p.t.err.get_or_insert(e);
            return p.t;
        }
    }
    p.r.take_id(Val::Open);
    match p.r.count(8) {
        Ok(n) => p.t.top = p.children(n, After::End),
        Err(e) => {
            p.t.err.get_or_insert(e);
        }
    }
    p.t
}

fn one_root(a: &mut Attrs, r: &mut Rd) -> Res<Val> {
    match r.ptr()? {
        Ptr::New(c, i) => {
            let v = a.body(r, c)?;
            r.done(i, v);
            Ok(v)
        }
        Ptr::Old(_, v) => Ok(v),
        Ptr::Null => Ok(Val::Skip),
    }
}

impl Parser<'_, '_> {
    /// Read `n` nodes. On a mistake what was read so far is kept and `t.err` is set, so the
    /// places counted from the start of the tree stay right.
    fn children(&mut self, n: usize, last: After) -> Vec<u32> {
        let mut out = Vec::with_capacity(n.min(1024));
        for i in 0..n {
            let after = if i + 1 < n { After::Node } else { last };
            match self.child(after) {
                Ok(c) => out.push(c),
                Err(e) => {
                    self.t.err.get_or_insert(e);
                }
            }
            if self.stopped {
                break;
            }
        }
        out
    }

    fn stop<T>(&mut self, e: String) -> Res<T> {
        self.stopped = true;
        Err(e)
    }

    fn child(&mut self, after: After) -> Res<u32> {
        match self.r.ptr() {
            Ok(Ptr::Old(_, Val::Node(n))) => Ok(n),
            Ok(Ptr::New(c @ (22 | 53 | 32), i)) => {
                if self.depth > MAX_DEPTH {
                    return self.stop("tree: too deep".into());
                }
                self.depth += 1;
                let r = self.node(c, i, after);
                self.depth -= 1;
                r
            }
            Ok(Ptr::New(c, _)) => {
                let e = self.r.fail::<()>(&format!("node of kind {c}")).unwrap_err();
                self.stop(e)
            }
            Ok(_) => {
                let e = self.r.fail::<()>("node expected").unwrap_err();
                self.stop(e)
            }
            Err(e) => self.stop(e),
        }
    }

    fn node(&mut self, class: i32, obj: usize, after: After) -> Res<u32> {
        let head = self.head(class);
        let (name, kind, flags, elem) = match head {
            Ok(h) => h,
            Err(e) => return self.stop(e),
        };
        let mut mat = NONE;
        let mut tabs = vec![];
        let mut bad = None;
        match self.r.count(4) {
            Ok(n) => {
                for _ in 0..n {
                    let v = match self.r.ptr() {
                        Ok(Ptr::Null) => {
                            self.root += 1;
                            Ok(self.roots.get(self.root - 1).copied().unwrap_or(Val::Skip))
                        }
                        Ok(Ptr::Old(_, v)) => Ok(v),
                        Ok(Ptr::New(c, i)) => self.a.body(&mut self.r, c).inspect(|v| self.r.done(i, *v)),
                        Err(e) => Err(e),
                    };
                    match v {
                        Ok(Val::Tab(t)) => tabs.push(t),
                        Ok(Val::Mat(m)) if mat == NONE => mat = m,
                        Ok(_) => {}
                        Err(e) => {
                            bad = Some(e);
                            break;
                        }
                    }
                }
            }
            Err(e) => bad = Some(e),
        }
        let mut kids = vec![];
        if bad.is_none() && class != 22 {
            match self.r.count(8) {
                Ok(n) => kids = self.children(n, if class == 32 { After::Trailer } else { After::Node }),
                Err(e) => bad = Some(e),
            }
        }
        let index = self.t.stored.len() as u32;
        if bad.is_none() && class == 32 && !self.stopped {
            let id = obj as i32 + 100;
            match self.trailer(id, after) {
                Ok(s) => self.t.parts.push((index, s)),
                Err(e) => bad = Some(e),
            }
        }
        let (mut size, mut height) = (1u64, 0);
        for k in &kids {
            let s = &self.t.stored[*k as usize];
            size = size.saturating_add(s.size);
            height = height.max(s.height);
        }
        let t0 = self.t.tab_refs.len() as u32;
        self.t.tab_refs.append(&mut tabs);
        let k0 = self.t.kid_refs.len() as u32;
        self.t.kid_refs.append(&mut kids);
        self.t.stored.push(Stored {
            tag: class as u8,
            flags,
            elem,
            name,
            kind,
            mat,
            tabs: (t0, self.t.tab_refs.len() as u32),
            kids: (k0, self.t.kid_refs.len() as u32),
            size,
            height: height + 1,
        });
        self.r.done(obj, Val::Node(index));
        if let Some(e) = bad {
            // keep the node, but nothing after it can be read
            self.t.err.get_or_insert(e);
            self.stopped = true;
        }
        Ok(index)
    }

    fn head(&mut self, class: i32) -> Res<(u32, u32, i32, u32)> {
        if class == 32 {
            self.r.bytes()?;
        }
        let name = self.r.text(self.a.book)?;
        let kind = self.a.key_opt(&mut self.r)?;
        let flags = self.r.i32()?;
        let elem = self.r.i32()?.max(0) as u32;
        let shown = kind.map(|k| self.a.book.key_pair(k).0).unwrap_or(0);
        Ok((name.unwrap_or(shown), kind.unwrap_or(NONE), flags, elem))
    }

    /// Behind the nodes of a file inside the model: its lights, then where it comes from.
    fn trailer(&mut self, id: i32, after: After) -> Res<Source> {
        let start = self.r.save();
        let mut first = None;
        for prefer_shared in [false, true] {
            match self.trailer_once(id, after, prefer_shared) {
                Ok(s) => return Ok(s),
                Err(e) => {
                    first.get_or_insert(e);
                    self.r.back(start);
                }
            }
        }
        match self.trailer_search(id, after) {
            Some(s) => Ok(s),
            None => Err(first.unwrap_or_default()),
        }
    }

    fn trailer_once(&mut self, id: i32, after: After, prefer_shared: bool) -> Res<Source> {
        if self.r.i32()? != 2 {
            return self.r.fail("end of a file");
        }
        let n = self.r.count(8)?;
        let mut unsure = false;
        for i in 0..n {
            match self.r.ptr()? {
                Ptr::New(27, o) => {
                    unsure |= self.light(i + 1 < n, prefer_shared)?;
                    self.r.done(o, Val::Skip);
                }
                Ptr::Old(27, _) => {}
                _ => return self.r.fail("light expected"),
            }
        }
        let s = self.source(id, after)?;
        if unsure && !self.at_end(id, after) {
            return self.r.fail("end of a file");
        }
        Ok(s)
    }

    /// One light. True when it could also be read another way.
    fn light(&mut self, more: bool, prefer_shared: bool) -> Res<bool> {
        if self.r.i32()? != 1 {
            return self.r.fail("light");
        }
        let has_asset = !matches!(self.r.at(0), Some(-1..=1));
        let mut old = false;
        let mut unsure = false;
        if !has_asset {
            self.r.i32()?;
        } else {
            old = self.r.is_ptr(182);
            // the number of a shared look can equal the number a new object would get
            unsure = old && self.r.at(0).is_some_and(|n| n >= 2 && (n as usize) < self.a.shared);
            if unsure && prefer_shared {
                self.r.i32()?;
                old = false;
            } else {
                self.a.asset(&mut self.r)?;
            }
        }
        self.r.skip_f64(12)?;
        let short = if more {
            let n = self.r.next_id();
            has_asset && (self.r.words(&[n, 27, 1, n + 1, 182]) || self.r.words(&[n, 27, 1, n + 1, 185]))
        } else {
            old && is_loader(self.r.d, self.r.pos + 28)
        };
        if !short {
            self.r.skip_f64(1)?;
        }
        Ok(unsure)
    }

    fn source(&mut self, id: i32, after: After) -> Res<Source> {
        let r = &mut self.r;
        r.skip_f64(3)?;
        r.i32()?;
        let mut s = source_head(r)?;
        r.i32()?;
        s.path = r.bytes()?.map(|b| String::from_utf8_lossy(b).to_string()).unwrap_or_default();
        r.skip_f64(7)?;
        // the short form ends with one zero, the long form with two numbers
        let last = r.i32()?;
        if last == 0 && self.at_end(id, after) {
            return Ok(s);
        }
        self.r.i32()?;
        Ok(s)
    }

    fn at_end(&self, id: i32, after: After) -> bool {
        let r = &self.r;
        match after {
            After::End => r.at(0) == Some(1) && r.left() <= 8,
            After::Trailer => r.at(0) == Some(2) && (r.at(4) == Some(0) || (r.at(4).is_some_and(|n| n > 0) && r.at(12) == Some(27)) || (r.at(8) == Some(1) && r.at(4).is_some_and(|n| n > 0))),
            After::Node => r.words(&[1, id]) || [22, 53, 32].iter().any(|c| r.is_ptr(*c)),
        }
    }

    /// When the lights can't be read: look for the name of the program behind them and go on
    /// from there, with the next object telling how many were passed over.
    fn trailer_search(&mut self, id: i32, after: After) -> Option<Source> {
        let start = self.r.pos;
        let mut p = start + 28;
        while p + 12 < self.r.d.len().min(start + 4_000_000) {
            if is_loader(self.r.d, p) {
                let m = self.r.save();
                self.r.pos = p - 28;
                if let Ok(s) = self.source_after_lights(id, after) {
                    return Some(s);
                }
                self.r.back(m);
            }
            p += 4;
        }
        None
    }

    fn source_after_lights(&mut self, id: i32, after: After) -> Res<Source> {
        let r = &mut self.r;
        r.skip_f64(3)?;
        r.i32()?;
        let mut s = source_head(r)?;
        r.i32()?;
        s.path = r.bytes()?.map(|b| String::from_utf8_lossy(b).to_string()).unwrap_or_default();
        r.skip_f64(7)?;
        r.i32()?;
        for long in [false, true] {
            if long {
                r.i32()?;
            }
            let (lead, class) = (r.at(0).unwrap_or(0), r.at(4).unwrap_or(0));
            let ahead = lead as i64 - r.next_id() as i64;
            match after {
                After::Node if matches!(class, 22 | 53 | 32) && (0..200_000).contains(&ahead) => {
                    for _ in 0..ahead {
                        r.take_id(Val::Skip);
                    }
                    return Ok(s);
                }
                After::Node if lead == 1 && class == id => return Ok(s),
                After::End if lead == 1 && r.left() <= 8 => return Ok(s),
                After::Trailer if lead == 2 => return Ok(s),
                _ => {}
            }
        }
        r.fail("after the lights")
    }
}

/// The program that read the original file, its format and its unit.
fn source_head(r: &mut Rd) -> Res<Source> {
    let loader = r.bytes()?.map(|b| String::from_utf8_lossy(b).trim_end_matches('\0').to_string()).unwrap_or_default();
    r.i32()?;
    let unit = r.i32()?;
    r.i32()?;
    r.skip_f64(6)?;
    r.i32()?;
    r.bytes()?;
    Ok(Source { node: NONE, loader, path: String::new(), unit })
}

/// Is there the name of a Navisworks file reader at this place?
fn is_loader(d: &[u8], at: usize) -> bool {
    let Some(n) = le32(d, at).filter(|n| (5..=64).contains(n)) else { return false };
    let Some(s) = d.get(at + 4..at + 4 + n as usize) else { return false };
    (s.starts_with(b"LcNwcLoaderPlugin:") || s.starts_with(b"lcodp") || s.starts_with(b"lcld") || s.starts_with(b"nwexport") || s.starts_with(b"lcop")) && s.iter().all(|c| c.is_ascii_graphic())
}

/// Could any name stand at this place?
fn is_word(d: &[u8], at: usize) -> bool {
    let Some(n) = le32(d, at).filter(|n| (3..=64).contains(n)) else { return false };
    d.get(at + 4..at + 4 + n as usize).is_some_and(|s| s[0].is_ascii_alphabetic() && s.iter().all(|c| c.is_ascii_graphic()))
}

/// The same from the piece that describes the whole model.
pub fn partition_source(d: &[u8]) -> Option<Source> {
    let first = (d.len().saturating_sub(256 * 1024) & !7) + 4;
    let at = |p: usize, left: usize| -> Option<Source> {
        let mut r = Rd::new(d, "file");
        r.pos = p;
        let mut s = source_head(&mut r).ok()?;
        r.i32().ok()?;
        s.path = r.bytes().ok()?.map(|b| String::from_utf8_lossy(b).to_string()).unwrap_or_default();
        r.skip_f64(7).ok()?;
        (r.left() <= left).then_some(s)
    };
    let places = || (first..d.len().saturating_sub(12)).step_by(4);
    // a program of an unknown name must fit exactly: its format, its units and the end
    let fits = |p: usize| {
        let after = p + 4 + (le32(d, p).unwrap_or(0) as usize).div_ceil(4) * 4;
        le32(d, after).is_some_and(|v| (1..1_000_000).contains(&v)) && le32(d, after + 4).is_some_and(|u| (0..=10).contains(&u)) && matches!(le32(d, after + 8), Some(0 | 1))
    };
    places().filter(|p| is_loader(d, *p)).find_map(|p| at(p, 24)).or_else(|| places().filter(|p| is_word(d, *p) && fits(*p)).find_map(|p| at(p, 12)))
}

/// What a cache file (.nwc) says about its origin: (path, reader).
pub fn cache_source(d: &[u8]) -> Option<(String, String)> {
    if le64(d, 0)? != 7 {
        return None;
    }
    let mut r = Rd::new(d, "origin");
    r.pos = 8;
    let text = |b: Option<&[u8]>| b.map(|b| String::from_utf8_lossy(b).trim_end_matches('\0').to_string()).unwrap_or_default();
    let path = text(r.bytes().ok()?);
    if r.i32().ok()? != -1 {
        return Some((path, String::new()));
    }
    r.i64().ok()?;
    r.i64().ok()?;
    let loader = r.bytes().ok().map(text).unwrap_or_default();
    Some((path, loader))
}

impl Tree {
    /// One line for every place a node is used, in reading order. The first is the whole model.
    /// Also the files the model is made of, with their lines.
    pub fn expand(&self) -> (Vec<Node>, Vec<Source>) {
        let size = self.top.iter().fold(1u64, |a, k| a.saturating_add(self.stored[*k as usize].size));
        let mut out: Vec<Node> = Vec::with_capacity(size.min(MAX_NODES) as usize);
        let mut files = vec![];
        out.push(Node { name: 0, kind: NONE, mat: NONE, parent: NONE, end: 0, tabs: 0, tab_n: 0, depth: 0, tag: 0, flags: 0, elem: 0 });
        // (stored node, its parent in `out`)
        let mut todo: Vec<(u32, u32)> = self.top.iter().rev().map(|k| (*k, 0)).collect();
        while let Some((s, parent)) = todo.pop() {
            if out.len() as u64 >= MAX_NODES {
                break;
            }
            let i = out.len() as u32;
            let n = &self.stored[s as usize];
            // the list grew with the nodes, so it is in their order
            if let Ok(k) = self.parts.binary_search_by_key(&s, |p| p.0) {
                files.push(Source { node: i, ..self.parts[k].1.clone() });
            }
            let up = out[parent as usize];
            out.push(Node {
                name: n.name,
                kind: n.kind,
                mat: if n.mat == NONE { up.mat } else { n.mat },
                parent,
                end: i + 1,
                tabs: n.tabs.0,
                tab_n: n.tabs.1 - n.tabs.0,
                depth: up.depth.saturating_add(1),
                tag: n.tag,
                flags: n.flags,
                elem: n.elem,
            });
            for k in self.kid_refs[n.kids.0 as usize..n.kids.1 as usize].iter().rev() {
                todo.push((*k, i));
            }
        }
        // ends, from the back
        for i in (1..out.len()).rev() {
            let (end, p) = (out[i].end, out[i].parent as usize);
            out[p].end = out[p].end.max(end);
        }
        out[0].end = out.len() as u32;
        (out, files)
    }
}
