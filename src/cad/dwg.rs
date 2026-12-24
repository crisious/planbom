//! Native DWG reader for AutoCAD R13 … 2018 files (AC1012, AC1014, AC1015, AC1018,
//! AC1021, AC1024, AC1027, AC1032).
//!
//! Only what a background drawing needs is decoded: layers, block definitions and the
//! 2D geometry and text of model space.

use super::{decode_text, release_name, text_place, Block, CadError, Color, Ent, RawDrawing, RawEnt, RawLayer};
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

const LIMIT: usize = 1 << 21;

fn le32(d: &[u8], o: usize) -> u32 {
    d.get(o..o + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]])).unwrap_or(0)
}

fn le64(d: &[u8], o: usize) -> u64 {
    d.get(o..o + 8).map(|b| u64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]])).unwrap_or(0)
}

// ---------------------------------------------------------------------------
// bit stream
// ---------------------------------------------------------------------------

#[derive(Clone)]
struct Bits<'a> {
    d: &'a [u8],
    pos: usize,
    end: usize,
    err: bool,
    v: u32,
}

impl<'a> Bits<'a> {
    fn new(d: &'a [u8], pos: usize, v: u32) -> Self {
        Bits { d, pos, end: d.len() * 8, err: false, v }
    }
    fn skip(&mut self, n: usize) {
        if self.pos.saturating_add(n) > self.end {
            self.err = true;
            self.pos = self.end;
        } else {
            self.pos += n;
        }
    }
    fn b(&mut self) -> bool {
        if self.pos >= self.end {
            self.err = true;
            return false;
        }
        let x = (self.d[self.pos >> 3] >> (7 - (self.pos & 7))) & 1;
        self.pos += 1;
        x != 0
    }
    fn bb(&mut self) -> u8 {
        let a = self.b() as u8;
        (a << 1) | self.b() as u8
    }
    fn b3(&mut self) -> u8 {
        let a = self.bb();
        (a << 1) | self.b() as u8
    }
    fn rc(&mut self) -> u8 {
        if self.pos + 8 > self.end {
            self.err = true;
            self.pos = self.end;
            return 0;
        }
        let i = self.pos >> 3;
        let s = self.pos & 7;
        self.pos += 8;
        if s == 0 {
            self.d[i]
        } else {
            (self.d[i] << s) | (self.d[i + 1] >> (8 - s))
        }
    }
    fn rs(&mut self) -> u16 {
        let a = self.rc() as u16;
        a | ((self.rc() as u16) << 8)
    }
    fn rl(&mut self) -> u32 {
        let a = self.rs() as u32;
        a | ((self.rs() as u32) << 16)
    }
    fn rd(&mut self) -> f64 {
        let mut b = [0u8; 8];
        for x in b.iter_mut() {
            *x = self.rc();
        }
        f64::from_le_bytes(b)
    }
    fn rd2(&mut self) -> [f64; 2] {
        let x = self.rd();
        [x, self.rd()]
    }
    fn bs(&mut self) -> u16 {
        match self.bb() {
            0 => self.rs(),
            1 => self.rc() as u16,
            2 => 0,
            _ => 256,
        }
    }
    fn bl(&mut self) -> u32 {
        match self.bb() {
            0 => self.rl(),
            1 => self.rc() as u32,
            2 => 0,
            _ => {
                self.err = true;
                0
            }
        }
    }
    fn bll(&mut self) -> u64 {
        let n = self.b3();
        let mut v = 0u64;
        for k in 0..n {
            v |= (self.rc() as u64) << (8 * k);
        }
        v
    }
    fn bd(&mut self) -> f64 {
        match self.bb() {
            0 => self.rd(),
            1 => 1.0,
            2 => 0.0,
            _ => {
                self.err = true;
                0.0
            }
        }
    }
    fn bd3(&mut self) -> [f64; 3] {
        let x = self.bd();
        let y = self.bd();
        [x, y, self.bd()]
    }
    fn dd(&mut self, def: f64) -> f64 {
        match self.bb() {
            0 => def,
            1 => {
                let mut b = def.to_le_bytes();
                for x in b.iter_mut().take(4) {
                    *x = self.rc();
                }
                f64::from_le_bytes(b)
            }
            2 => {
                let mut b = def.to_le_bytes();
                b[4] = self.rc();
                b[5] = self.rc();
                for x in b.iter_mut().take(4) {
                    *x = self.rc();
                }
                f64::from_le_bytes(b)
            }
            _ => self.rd(),
        }
    }
    /// thickness
    fn bt(&mut self) -> f64 {
        if self.v >= 15 && self.b() {
            0.0
        } else {
            self.bd()
        }
    }
    /// extrusion
    fn be(&mut self) -> [f64; 3] {
        if self.v >= 15 && self.b() {
            [0.0, 0.0, 1.0]
        } else {
            self.bd3()
        }
    }
    fn mc(&mut self) -> i64 {
        let mut r: u64 = 0;
        let mut sh = 0;
        for _ in 0..9 {
            let b = self.rc();
            if b & 0x80 == 0 {
                r |= ((b & 0x3F) as u64) << sh;
                return if b & 0x40 != 0 { -(r as i64) } else { r as i64 };
            }
            r |= ((b & 0x7F) as u64) << sh;
            sh += 7;
        }
        self.err = true;
        0
    }
    fn umc(&mut self) -> u64 {
        let mut r: u64 = 0;
        let mut sh = 0;
        for _ in 0..9 {
            let b = self.rc();
            r |= ((b & 0x7F) as u64) << sh;
            if b & 0x80 == 0 {
                return r;
            }
            sh += 7;
        }
        self.err = true;
        0
    }
    fn ms(&mut self) -> u32 {
        let mut r: u32 = 0;
        let mut sh = 0;
        for _ in 0..3 {
            let w = self.rs();
            r |= ((w & 0x7FFF) as u32) << sh;
            if w & 0x8000 == 0 {
                return r;
            }
            sh += 15;
        }
        self.err = true;
        0
    }
    fn bot(&mut self) -> u16 {
        match self.bb() {
            0 => self.rc() as u16,
            1 => self.rc() as u16 + 0x1F0,
            _ => self.rs(),
        }
    }
    fn h(&mut self) -> (u8, u64) {
        let c = self.rc();
        let n = (c & 0x0F) as usize;
        if n > 8 {
            self.err = true;
            return (0, 0);
        }
        let mut v = 0u64;
        for _ in 0..n {
            v = (v << 8) | self.rc() as u64;
        }
        (c >> 4, v)
    }
    /// Handle reference, resolving codes relative to the owning object's handle.
    fn hr(&mut self, own: u64) -> u64 {
        let (code, v) = self.h();
        match code {
            6 => own.wrapping_add(1),
            8 => own.wrapping_sub(1),
            0xA => own.wrapping_add(v),
            0xC => own.wrapping_sub(v),
            _ => v,
        }
    }
    fn t8(&mut self) -> Vec<u8> {
        let n = self.bs() as usize;
        if self.pos + n * 8 > self.end {
            self.err = true;
            return vec![];
        }
        (0..n).map(|_| self.rc()).collect()
    }
    fn tu(&mut self) -> String {
        let n = self.bs() as usize;
        if self.pos + n * 16 > self.end {
            self.err = true;
            return String::new();
        }
        let u: Vec<u16> = (0..n).map(|_| self.rs()).collect();
        String::from_utf16_lossy(&u).trim_end_matches('\0').to_string()
    }
}

/// The string stream of an R2007+ object ends where the handle stream starts.
fn string_stream(d: &[u8], endbit: usize, objend: usize, v: u32) -> Option<Bits<'_>> {
    if endbit < 34 || endbit > objend {
        return None;
    }
    let mut r = Bits::new(d, endbit - 1, v);
    if !r.b() {
        return None;
    }
    r.pos = endbit - 17;
    let lo = r.rs() as usize;
    let (size, start) = if lo & 0x8000 != 0 {
        r.pos = endbit - 33;
        let hi = r.rs() as usize;
        ((lo & 0x7FFF) | (hi << 15), endbit - 33)
    } else {
        (lo, endbit - 17)
    };
    if size > start || r.err {
        return None;
    }
    let mut s = Bits::new(d, start - size, v);
    s.end = start;
    Some(s)
}

fn decode(b: &[u8], cp: u16) -> String {
    let n = b.iter().rposition(|&c| c != 0).map(|k| k + 1).unwrap_or(0);
    let b = &b[..n];
    if cp == 30 && !b.is_ascii() && std::str::from_utf8(b).is_err() {
        return encoding_rs::WINDOWS_1252.decode(b).0.into_owned();
    }
    decode_text(b)
}

fn aci(i: i32) -> Color {
    match i {
        0 => Color::ByBlock,
        1..=255 => Color::Aci(i as u8),
        -255..=-1 => Color::Aci((-i) as u8),
        _ => Color::ByLayer,
    }
}

fn method(rgb: u32, idx: i32) -> Color {
    match rgb >> 24 {
        0xC0 => Color::ByLayer,
        0xC1 => Color::ByBlock,
        0xC2 => Color::Rgb((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8),
        0xC3 => aci((rgb & 0xFF) as i32),
        _ => aci(idx),
    }
}

// ---------------------------------------------------------------------------
// containers
// ---------------------------------------------------------------------------

struct Lz<'a> {
    s: &'a [u8],
    i: usize,
}

impl<'a> Lz<'a> {
    fn byte(&mut self) -> u8 {
        let b = self.s.get(self.i).copied().unwrap_or(0x11);
        self.i += 1;
        b
    }
    fn literal_length(&mut self, op: &mut u8) -> usize {
        let b = self.byte();
        *op = 0;
        match b {
            0x01..=0x0F => b as usize + 3,
            0 => {
                let mut total = 0x0F;
                loop {
                    let b = self.byte();
                    if b != 0 {
                        return total + b as usize + 3;
                    }
                    total += 0xFF;
                    if self.i > self.s.len() {
                        return 0;
                    }
                }
            }
            _ => {
                *op = b;
                0
            }
        }
    }
    fn long_count(&mut self) -> usize {
        let b = self.byte();
        if b != 0 {
            return b as usize;
        }
        let mut total = 0xFF;
        loop {
            let b = self.byte();
            if b != 0 {
                return total + b as usize;
            }
            total += 0xFF;
            if self.i > self.s.len() {
                return total;
            }
        }
    }
    fn two_byte_offset(&mut self, lit: &mut usize) -> usize {
        let a = self.byte();
        let b = self.byte();
        *lit = (a & 3) as usize;
        ((a >> 2) as usize) | ((b as usize) << 6)
    }
}

/// LZ77 variant used by R2004+ section pages.
fn decompress(src: &[u8], out_len: usize) -> Vec<u8> {
    let mut z = Lz { s: src, i: 0 };
    let mut out: Vec<u8> = Vec::with_capacity(out_len);
    let mut op = 0u8;
    let lit = z.literal_length(&mut op);
    for _ in 0..lit {
        out.push(z.byte());
    }
    while z.i < src.len() && out.len() < out_len {
        if op == 0 {
            op = z.byte();
        }
        let mut lit = 0usize;
        let (count, offset);
        if op >= 0x40 {
            count = (op >> 4) as usize - 1;
            let b2 = z.byte();
            offset = ((b2 as usize) << 2) | ((op as usize & 0x0C) >> 2);
            if op & 3 != 0 {
                lit = (op & 3) as usize;
                op = 0;
            } else {
                lit = z.literal_length(&mut op);
            }
        } else if (0x21..=0x3F).contains(&op) {
            count = op as usize - 0x1E;
            offset = z.two_byte_offset(&mut lit);
            if lit != 0 {
                op = 0;
            } else {
                lit = z.literal_length(&mut op);
            }
        } else if op == 0x20 {
            count = z.long_count() + 0x21;
            offset = z.two_byte_offset(&mut lit);
            if lit != 0 {
                op = 0;
            } else {
                lit = z.literal_length(&mut op);
            }
        } else if (0x12..=0x1F).contains(&op) {
            count = (op & 0x0F) as usize + 2;
            offset = z.two_byte_offset(&mut lit) + 0x3FFF;
            if lit != 0 {
                op = 0;
            } else {
                lit = z.literal_length(&mut op);
            }
        } else if op == 0x10 {
            count = z.long_count() + 9;
            offset = z.two_byte_offset(&mut lit) + 0x3FFF;
            if lit != 0 {
                op = 0;
            } else {
                lit = z.literal_length(&mut op);
            }
        } else {
            break; // 0x11 ends the stream; anything else is invalid
        }
        let Some(start) = out.len().checked_sub(offset + 1) else { break };
        for k in 0..count {
            if out.len() >= out_len {
                break;
            }
            let b = out[start + k];
            out.push(b);
        }
        for _ in 0..lit {
            out.push(z.byte());
        }
    }
    out.resize(out_len, 0);
    out
}

fn system_page(d: &[u8], addr: usize, ty: u32) -> Option<Vec<u8>> {
    if le32(d, addr) != ty {
        return None;
    }
    let dsize = le32(d, addr + 4) as usize;
    let csize = le32(d, addr + 8) as usize;
    let ctype = le32(d, addr + 12);
    let data = d.get(addr + 20..addr.checked_add(20 + csize)?)?;
    if dsize > LIMIT * 8 {
        return None;
    }
    Some(if ctype == 2 { decompress(data, dsize) } else { data.to_vec() })
}

/// Sections of an R2004+ file (page map → section map → data pages).
fn sections_2004(d: &[u8], want: &[&str]) -> Result<HashMap<String, Vec<u8>>, CadError> {
    let bad = |s: &str| CadError::Broken(s.to_string());
    let mut hdr = [0u8; 0x6C];
    let mut seed: u32 = 1;
    for (k, b) in hdr.iter_mut().enumerate() {
        seed = seed.wrapping_mul(0x343FD).wrapping_add(0x269EC3);
        *b = d[0x80 + k] ^ (seed >> 16) as u8;
    }
    if &hdr[0..11] != b"AcFssFcAJMB" {
        return Err(bad("file header"));
    }
    let pm_addr = (le64(&hdr, 0x54) as usize).saturating_add(0x100);
    let sm_id = le32(&hdr, 0x5C);
    let pm = system_page(d, pm_addr, 0x4163_0E3B).ok_or_else(|| bad("page map"))?;
    let mut pages: HashMap<u32, usize> = HashMap::new();
    let mut addr = 0x100usize;
    let mut k = 0;
    while k + 8 <= pm.len() {
        let num = le32(&pm, k) as i32;
        let size = le32(&pm, k + 4) as usize;
        k += 8;
        if num >= 0 {
            pages.insert(num as u32, addr);
        } else {
            k += 16;
        }
        addr = addr.saturating_add(size);
    }
    let sm_addr = *pages.get(&sm_id).ok_or_else(|| bad("section map"))?;
    let sm = system_page(d, sm_addr, 0x4163_003B).ok_or_else(|| bad("section map"))?;
    let ndesc = le32(&sm, 0) as usize;
    let mut k = 20;
    let mut out = HashMap::new();
    for _ in 0..ndesc.min(256) {
        if k + 96 > sm.len() {
            break;
        }
        let size = le64(&sm, k) as usize;
        let npages = le32(&sm, k + 8) as usize;
        let maxd = (le32(&sm, k + 12) as usize).min(0x10_0000);
        let compressed = le32(&sm, k + 20);
        let encrypted = le32(&sm, k + 28);
        let name: String = sm[k + 32..k + 96].iter().take_while(|&&c| c != 0).map(|&c| c as char).collect();
        k += 96;
        let take = want.contains(&name.as_str()) && encrypted != 1;
        let mut buf: Vec<u8> = Vec::new();
        for _ in 0..npages.min(1 << 16) {
            if k + 16 > sm.len() {
                break;
            }
            let pnum = le32(&sm, k);
            let psize = le32(&sm, k + 4) as usize;
            let start = le64(&sm, k + 8) as usize;
            k += 16;
            if !take || start > LIMIT * 64 {
                continue;
            }
            let Some(&pa) = pages.get(&pnum) else { continue };
            let mask = 0x4164_536Bu32 ^ (pa as u32);
            let mut csize = (le32(d, pa + 8) ^ mask) as usize;
            if csize == 0 || csize > d.len() {
                csize = psize;
            }
            let Some(src) = d.get(pa + 32..(pa + 32 + csize).min(d.len())) else { continue };
            let part = if compressed == 2 { decompress(src, maxd) } else { src.to_vec() };
            if buf.len() < start + part.len() {
                buf.resize(start + part.len(), 0);
            }
            buf[start..start + part.len()].copy_from_slice(&part);
        }
        if take {
            if size > 0 && buf.len() > size {
                buf.truncate(size);
            }
            out.insert(name, buf);
        }
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// AutoCAD 2007 (AC1021) container: Reed-Solomon interleaved pages and its own LZ
// ---------------------------------------------------------------------------

/// Undo the Reed-Solomon interleaving (no error correction): `k` data bytes per block.
fn rs_deinterleave(src: &[u8], blocks: usize, k: usize) -> Vec<u8> {
    let mut out = vec![0u8; blocks * k];
    for i in 0..blocks {
        for j in 0..k {
            out[i * k + j] = src.get(j * blocks + i).copied().unwrap_or(0);
        }
    }
    out
}

/// Literal runs are stored as blocks in reverse order: (offset, length) in output order.
const R21_LIT: [&[(u8, u8)]; 32] = [
    &[],
    &[(0, 1)],
    &[(1, 1), (0, 1)],
    &[(2, 1), (1, 1), (0, 1)],
    &[(0, 4)],
    &[(4, 1), (0, 4)],
    &[(5, 1), (1, 4), (0, 1)],
    &[(6, 1), (5, 1), (1, 4), (0, 1)],
    &[(0, 8)],
    &[(8, 1), (0, 8)],
    &[(9, 1), (1, 8), (0, 1)],
    &[(10, 1), (9, 1), (1, 8), (0, 1)],
    &[(8, 4), (0, 8)],
    &[(12, 1), (8, 4), (0, 8)],
    &[(13, 1), (9, 4), (1, 8), (0, 1)],
    &[(14, 1), (13, 1), (9, 4), (1, 8), (0, 1)],
    &[(0, 16)],
    &[(9, 8), (8, 1), (0, 8)],
    &[(17, 1), (1, 16), (0, 1)],
    &[(18, 1), (17, 1), (16, 1), (0, 16)],
    &[(16, 4), (0, 16)],
    &[(20, 1), (16, 4), (0, 16)],
    &[(21, 1), (20, 1), (16, 4), (0, 16)],
    &[(22, 1), (21, 1), (20, 1), (16, 4), (0, 16)],
    &[(16, 8), (0, 16)],
    &[(17, 8), (16, 1), (0, 16)],
    &[(25, 1), (17, 8), (16, 1), (0, 16)],
    &[(26, 1), (25, 1), (17, 8), (16, 1), (0, 16)],
    &[(24, 4), (16, 8), (0, 16)],
    &[(28, 1), (24, 4), (16, 8), (0, 16)],
    &[(29, 1), (28, 1), (24, 4), (16, 8), (0, 16)],
    &[(30, 1), (26, 4), (18, 8), (2, 16), (1, 1), (0, 1)],
];

fn r21_literal(dst: &mut Vec<u8>, mut src: &[u8]) {
    // a 16-byte block is itself two 8-byte blocks in reverse order
    let put = |dst: &mut Vec<u8>, s: &[u8], o: usize, l: usize| {
        if l == 16 {
            dst.extend_from_slice(&s[o + 8..o + 16]);
            dst.extend_from_slice(&s[o..o + 8]);
        } else {
            dst.extend_from_slice(&s[o..o + l]);
        }
    };
    while src.len() >= 32 {
        put(dst, src, 16, 16);
        put(dst, src, 0, 16);
        src = &src[32..];
    }
    for &(o, l) in R21_LIT[src.len()] {
        put(dst, src, o as usize, l as usize);
    }
}

struct Lz21<'a> {
    s: &'a [u8],
    i: usize,
}

impl<'a> Lz21<'a> {
    fn byte(&mut self) -> u8 {
        let b = self.s.get(self.i).copied().unwrap_or(0);
        self.i += 1;
        b
    }
    fn literal_length(&mut self, op: u8) -> usize {
        let mut len = op as usize + 8;
        if len == 0x17 {
            let n = self.byte() as usize;
            len += n;
            if n == 0xFF {
                loop {
                    let n = self.byte() as usize | (self.byte() as usize) << 8;
                    len += n;
                    if n != 0xFFFF || self.i >= self.s.len() {
                        break;
                    }
                }
            }
        }
        len
    }
    /// (offset, length) of a back reference; updates the opcode.
    fn instruction(&mut self, op: &mut u8) -> (usize, usize) {
        match *op >> 4 {
            0 => {
                let mut len = (*op & 0xF) as usize + 0x13;
                let o = self.byte() as usize;
                *op = self.byte();
                len += ((*op >> 3) & 0x10) as usize;
                ((((*op & 0x78) as usize) << 5) + 1 + o, len)
            }
            1 => {
                let len = (*op & 0xF) as usize + 3;
                let o = self.byte() as usize;
                *op = self.byte();
                ((((*op & 0xF8) as usize) << 5) + 1 + o, len)
            }
            2 => {
                let mut o = self.byte() as usize;
                o |= (self.byte() as usize) << 8;
                let mut len = (*op & 7) as usize;
                if *op & 8 == 0 {
                    *op = self.byte();
                    len += (*op & 0xF8) as usize;
                } else {
                    o += 1;
                    len += (self.byte() as usize) << 3;
                    *op = self.byte();
                    len += (((*op & 0xF8) as usize) << 8) + 0x100;
                }
                (o, len)
            }
            _ => {
                let len = (*op >> 4) as usize;
                let o = (*op & 0xF) as usize;
                *op = self.byte();
                ((((*op & 0xF8) as usize) << 1) + o + 1, len)
            }
        }
    }
}

fn decompress21(src: &[u8], out_len: usize) -> Vec<u8> {
    let mut dst: Vec<u8> = Vec::with_capacity(out_len.min(LIMIT * 64));
    let n = src.len();
    let mut z = Lz21 { s: src, i: 0 };
    if n < 2 {
        return vec![0; out_len];
    }
    let mut length = 0usize;
    let mut op = z.byte();
    if op & 0xF0 == 0x20 {
        z.i += 2;
        length = (z.byte() & 7) as usize;
    }
    'outer: while z.i < n {
        if length == 0 {
            length = z.literal_length(op);
        }
        if z.i + length > n || dst.len() + length > out_len {
            break;
        }
        r21_literal(&mut dst, &src[z.i..z.i + length]);
        z.i += length;
        if z.i >= n {
            break;
        }
        op = z.byte();
        let (mut off, mut len) = z.instruction(&mut op);
        loop {
            if off == 0 || off > dst.len() || dst.len() + len > out_len {
                break 'outer;
            }
            let from = dst.len() - off;
            for k in 0..len {
                let b = dst[from + k];
                dst.push(b);
            }
            length = (op & 7) as usize;
            if length != 0 || z.i >= n {
                break;
            }
            op = z.byte();
            if op >> 4 == 0 {
                break;
            }
            if op >> 4 == 0x0F {
                op &= 0x0F;
            }
            let (o, l) = z.instruction(&mut op);
            off = o;
            len = l;
        }
    }
    dst.resize(out_len, 0);
    dst
}

/// A system page (page map, section map): RS(255,239) interleaved, maybe compressed.
fn system_page21(d: &[u8], addr: usize, size_comp: usize, size_uncomp: usize, repeat: usize) -> Option<Vec<u8>> {
    if size_uncomp == 0 || size_uncomp > LIMIT * 8 || repeat == 0 || repeat > 64 {
        return None;
    }
    let pesize = ((size_comp + 7) & !7) * repeat;
    let blocks = (pesize + 238) / 239;
    let page_size = (blocks * 255 + 7) & !7;
    let raw = d.get(addr..(addr + page_size).min(d.len()))?;
    let pe = rs_deinterleave(raw, blocks, 239);
    Some(if size_comp < size_uncomp { decompress21(&pe[..size_comp.min(pe.len())], size_uncomp) } else { pe[..size_uncomp.min(pe.len())].to_vec() })
}

/// Sections of an AutoCAD 2007 file.
fn sections_2007(d: &[u8], want: &[&str]) -> Result<HashMap<String, Vec<u8>>, CadError> {
    let bad = |s: &str| CadError::Broken(s.to_string());
    let raw = d.get(0x80..0x80 + 0x3D8).ok_or_else(|| bad("file header"))?;
    let pe = rs_deinterleave(raw, 3, 239);
    let clen = i32::from_le_bytes([pe[24], pe[25], pe[26], pe[27]]);
    let hdr = if clen > 0 { decompress21(&pe[32..(32 + clen as usize).min(pe.len())], 0x110) } else { pe[32..32 + 0x110].to_vec() };
    let q = |k: usize| le64(&hdr, k * 8) as usize;
    let (pm_off, pm_corr, pm_comp, pm_uncomp) = (q(7), q(3), q(10), q(11));
    let (sm_comp, sm_id, sm_uncomp, sm_corr) = (q(22), q(24) as i64, q(25), q(27));
    let pm = system_page21(d, 0x480usize.saturating_add(pm_off), pm_comp, pm_uncomp, pm_corr).ok_or_else(|| bad("page map"))?;
    let mut pages: HashMap<i64, (usize, usize)> = HashMap::new();
    let mut addr = 0x480usize;
    let mut k = 0;
    while k + 16 <= pm.len() {
        let size = le64(&pm, k) as usize;
        let id = le64(&pm, k + 8) as i64;
        k += 16;
        pages.insert(id.abs(), (addr, size));
        addr = addr.saturating_add(size);
    }
    let &(sm_addr, _) = pages.get(&sm_id).ok_or_else(|| bad("section map"))?;
    let sm = system_page21(d, sm_addr, sm_comp, sm_uncomp, sm_corr).ok_or_else(|| bad("section map"))?;
    let mut out = HashMap::new();
    let mut k = 0;
    while k + 64 <= sm.len() {
        let data_size = le64(&sm, k) as usize;
        let name_len = le64(&sm, k + 32) as usize;
        let npages = le64(&sm, k + 56) as usize;
        k += 64;
        if name_len > 512 || k + name_len > sm.len() {
            break;
        }
        let units: Vec<u16> = sm[k..k + name_len].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&c| c != 0).collect();
        let name = String::from_utf16_lossy(&units);
        k += name_len;
        let take = want.contains(&name.as_str()) && data_size <= LIMIT * 64;
        let mut buf = if take { vec![0u8; data_size] } else { vec![] };
        for _ in 0..npages.min(1 << 16) {
            if k + 56 > sm.len() {
                break;
            }
            let p_off = le64(&sm, k) as usize;
            let p_id = le64(&sm, k + 16) as i64;
            let p_uncomp = le64(&sm, k + 24) as usize;
            let p_comp = le64(&sm, k + 32) as usize;
            k += 56;
            if !take || p_off >= buf.len() {
                continue;
            }
            let Some(&(pa, psize)) = pages.get(&p_id) else { continue };
            let n = p_uncomp.min(buf.len() - p_off);
            if p_comp < p_uncomp {
                let pesize = (p_comp + 7) & !7;
                let blocks = (pesize + 250) / 251;
                let Some(src) = d.get(pa..(pa + psize.max(blocks * 255)).min(d.len())) else { continue };
                let pe = rs_deinterleave(src, blocks, 251);
                let part = decompress21(&pe[..p_comp.min(pe.len())], p_uncomp);
                buf[p_off..p_off + n].copy_from_slice(&part[..n]);
            } else if let Some(src) = d.get(pa..pa + n) {
                buf[p_off..p_off + n].copy_from_slice(src);
            }
        }
        if take {
            out.insert(name, buf);
        }
    }
    Ok(out)
}

/// Section locators of an R13–R2000 file: (record number, address, size).
fn locators(d: &[u8]) -> Vec<(u8, usize, usize)> {
    let n = le32(d, 0x15) as usize;
    (0..n.min(8))
        .filter_map(|k| {
            let o = 0x19 + k * 9;
            Some((*d.get(o)?, le32(d, o + 1) as usize, le32(d, o + 5) as usize))
        })
        .collect()
}

/// Object map: (handle, offset) pairs, delta-coded in sections of at most 2 KB.
fn read_map(m: &[u8]) -> Vec<(u64, i64)> {
    let mut out = Vec::new();
    let mut pos = 0usize;
    while pos + 2 <= m.len() {
        let size = ((m[pos] as usize) << 8) | m[pos + 1] as usize;
        if size <= 2 {
            break;
        }
        let end = (pos + size).min(m.len());
        let mut r = Bits::new(m, (pos + 2) * 8, 0);
        r.end = end * 8;
        let (mut h, mut o) = (0u64, 0i64);
        while r.pos < r.end {
            let dh = r.umc();
            let dof = r.mc();
            if r.err {
                break;
            }
            h = h.wrapping_add(dh);
            o += dof;
            out.push((h, o));
        }
        pos = end + 2;
    }
    out
}

/// Class numbers (500+) to DXF names, R13–R2000.
fn read_classes(d: &[u8], start: usize, v: u32, cp: u16) -> HashMap<u16, String> {
    let mut out = HashMap::new();
    let size = le32(d, start + 16) as usize;
    let end = ((start + 20).saturating_add(size) * 8).min(d.len() * 8);
    let mut r = Bits::new(d, (start + 20) * 8, v);
    r.end = end;
    while r.pos + 16 < end {
        let num = r.bs();
        r.bs();
        r.t8();
        r.t8();
        let dxf = r.t8();
        r.b();
        r.bs();
        if r.err {
            break;
        }
        out.insert(num, decode(&dxf, cp).to_ascii_uppercase());
    }
    out
}

/// Class numbers (500+) to DXF names, R2004 and later (section "AcDb:Classes").
fn read_classes_2004(d: &[u8], v: u32, maint: u8) -> HashMap<u16, String> {
    let mut out = HashMap::new();
    if d.len() < 32 {
        return out;
    }
    let size = le32(d, 16) as usize;
    let at = if v >= 32 || (v >= 24 && maint > 3) { 24 } else { 20 };
    let mut r = Bits::new(d, at * 8, v);
    r.end = ((at + size).min(d.len())) * 8;
    let mut s = None;
    if v >= 21 {
        let bits = r.rl() as usize;
        let end = (at * 8 + bits).min(d.len() * 8);
        s = string_stream(d, end, d.len() * 8, v);
    }
    let max = r.bs();
    r.rc();
    r.rc();
    r.b();
    let count = (max as usize).saturating_sub(499).min(4000);
    for _ in 0..count {
        let num = r.bs();
        r.bs();
        let dxf = if v >= 21 {
            match s.as_mut() {
                Some(s) => {
                    s.tu();
                    s.tu();
                    s.tu()
                }
                None => String::new(),
            }
        } else {
            r.t8();
            r.t8();
            decode(&r.t8(), 30)
        };
        r.b();
        r.bs();
        for _ in 0..5 {
            r.bl();
        }
        if r.err || num < 500 {
            break;
        }
        out.insert(num, dxf.to_ascii_uppercase());
    }
    out
}

/// What the header says about the drawing's units.
#[derive(Clone, Copy, Debug, Default)]
struct HeadUnits {
    insunits: Option<u16>,
    lunits: Option<u16>,
}

/// Walk the header variables up to INSUNITS (they are stored without names, in a fixed order).
fn header_units(d: &[u8], v: u32, maint: u8) -> HeadUnits {
    const MARK: [u8; 16] = [0xCF, 0x7B, 0x1F, 0x23, 0xFD, 0xDE, 0x38, 0xA9, 0x5F, 0x7C, 0x68, 0xB8, 0x4E, 0x6D, 0x33, 0x5F];
    let mut out = HeadUnits::default();
    if d.len() < 64 || d[0..16] != MARK {
        return out;
    }
    let size = le32(d, 16) as usize;
    let at = if v >= 32 || (v >= 24 && maint > 3) { 24 } else { 20 };
    let mut r = Bits::new(d, at * 8, v);
    r.end = (at + size).min(d.len()) * 8;
    if v >= 21 {
        r.rl();
    }
    // text and handles sit in their own streams from 2007 on
    fn tx(r: &mut Bits, n: usize) {
        if r.v < 21 {
            for _ in 0..n {
                r.t8();
            }
        }
    }
    fn ha(r: &mut Bits, n: usize) {
        if r.v < 21 {
            for _ in 0..n {
                r.h();
            }
        }
    }
    fn bs(r: &mut Bits, n: usize) {
        for _ in 0..n {
            r.bs();
        }
    }
    fn bl(r: &mut Bits, n: usize) {
        for _ in 0..n {
            r.bl();
        }
    }
    fn bd(r: &mut Bits, n: usize) {
        for _ in 0..n {
            r.bd();
        }
    }
    fn cmc(r: &mut Bits, n: usize) {
        for _ in 0..n {
            r.bs();
            if r.v >= 18 {
                r.bl();
                let fl = r.rc();
                tx(r, (fl & 1) as usize + (fl >> 1 & 1) as usize);
            }
        }
    }
    let old = v <= 14;
    let r = &mut r;
    if v >= 27 {
        r.bll();
    }
    bd(r, 4);
    tx(r, 4);
    bl(r, 2);
    if old {
        bs(r, 1);
    }
    if v < 18 {
        ha(r, 1);
    }
    // on/off settings: DIMASO DIMSHO (DIMSAV) PLINEGEN … LIMCHECK (BLIPMODE) USRTIMER … SPLFRAME
    // (ATTREQ ATTDIA) MIRRTEXT WORLDVIEW (WIREFRAME) TILEMODE PLIMCHECK VISRETAIN (DELOBJ) DISPSILH PELLIPSE
    r.skip(2 + 7 + 4 + 2 + 3 + 2 + if old { 6 } else { 0 } + (v >= 18) as usize);
    bs(r, 1); // PROXIGRAPHICS
    if old {
        bs(r, 1);
    }
    bs(r, 1); // TREEDEPTH
    let lunits = r.bs();
    if r.err || !(1..=5).contains(&lunits) {
        return out;
    }
    out.lunits = Some(lunits);
    if old {
        return out; // INSUNITS came with R2000
    }
    bs(r, 3); // LUPREC AUNITS AUPREC
    bs(r, 2); // ATTMODE PDMODE
    if v >= 18 {
        bl(r, 3);
    }
    bs(r, 19);
    bd(r, 21);
    if v <= 18 {
        tx(r, 1); // MENUNAME
    }
    bl(r, 4);
    if v >= 18 {
        bl(r, 3);
    }
    bl(r, 4);
    cmc(r, 1); // CECOLOR
    r.h(); // HANDSEED stays in this stream
    ha(r, 5);
    bd(r, 1); // PSVPSCALE
    for _ in 0..2 {
        // paper space, then model space
        bd(r, 9);
        r.skip(4 * 64);
        bd(r, 10);
        ha(r, 2);
        bs(r, 1);
        ha(r, 1);
        bd(r, 18);
    }
    // dimension settings
    tx(r, 2);
    bd(r, 9);
    if v >= 21 {
        bd(r, 2);
        bs(r, 1);
        cmc(r, 1);
    }
    r.skip(6);
    bs(r, if v >= 21 { 4 } else { 3 });
    bd(r, 9);
    r.skip(1);
    bs(r, 1);
    r.skip(4);
    cmc(r, 3);
    bs(r, 11);
    r.skip(2);
    bs(r, 4);
    r.skip(1);
    bs(r, 1);
    if v >= 21 {
        r.skip(1);
    }
    if v >= 24 {
        r.skip(1);
        bd(r, 2);
    }
    ha(r, 5);
    bs(r, 2);
    // table and dictionary handles
    ha(r, if v <= 15 { 13 } else { 12 });
    bs(r, 2); // TSTACKALIGN TSTACKSIZE
    tx(r, 2);
    ha(r, if v >= 18 { 5 } else { 3 });
    let weights = r.bl();
    let ins = r.bs();
    if !r.err && ins <= 24 && weights <= 0xFFFF {
        out.insunits = Some(ins);
    }
    out
}

/// MEASUREMENT from the template section: false = imperial, true = metric.
fn template_metric(d: &[u8]) -> Option<bool> {
    let n = u16::from_le_bytes([*d.first()?, *d.get(1)?]) as usize;
    match u16::from_le_bytes([*d.get(2 + n)?, *d.get(3 + n)?]) {
        0 => Some(false),
        1 => Some(true),
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// objects
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
enum Kind {
    Ent(Ent),
    Insert { block: u64, p: [f64; 2], sx: f64, sy: f64, rot: f64, cols: u32, rows: u32, dx: f64, dy: f64 },
    Dim { block: u64 },
    /// mode 0: 2D, 1: 3D, 2: polyface mesh
    Poly { closed: bool, mode: u8, nowned: usize, owned: Vec<u64>, first: u64, last: u64 },
    Vertex { p: [f64; 2], bulge: f64, flags: u8 },
    Face([i32; 4]),
}

struct EntRec {
    handle: u64,
    entmode: u8,
    owner: u64,
    layer: u64,
    color: Color,
    invisible: bool,
    next: u64,
    flip: bool,
    kind: Kind,
    /// annotation or fill, not work to measure
    aux: bool,
}

enum Obj {
    Layer(RawLayer),
    /// `rep`: the dynamic block that an anonymous block stands for (0 = none)
    BlockHdr { name: String, base: [f64; 2], xref: bool, rep: u64 },
    Ent(EntRec),
    Other,
}

struct Reader<'a> {
    v: u32,
    buf: &'a [u8],
    cp: u16,
    classes: HashMap<u16, String>,
}

fn p2(p: [f64; 3]) -> [f64; 2] {
    [p[0], p[1]]
}

impl<'a> Reader<'a> {
    fn text(&self, r: &mut Bits, s: &mut Option<Bits>) -> String {
        if self.v >= 21 {
            match s.as_mut() {
                Some(s) => s.tu(),
                None => String::new(),
            }
        } else {
            let b = r.t8();
            decode(&b, self.cp)
        }
    }

    /// Object colour (layers): (colour, index was negative = layer off)
    fn cmc(&self, r: &mut Bits, s: &mut Option<Bits>) -> (Color, bool) {
        let idx = r.bs() as i16 as i32;
        if self.v < 18 {
            return (aci(idx), idx < 0);
        }
        let rgb = r.bl();
        let fl = r.rc();
        if fl & 1 != 0 {
            self.text(r, s);
        }
        if fl & 2 != 0 {
            self.text(r, s);
        }
        (method(rgb, idx), idx < 0)
    }

    /// Entity colour: (colour, a colour-book handle follows in the handle stream)
    fn enc(&self, r: &mut Bits) -> (Color, bool) {
        let raw = r.bs();
        if self.v < 18 {
            return (aci(raw as i16 as i32), false);
        }
        let fl = raw >> 8;
        let idx = (raw & 0x1FF) as i32;
        let mut c = aci(idx);
        // a colour-book colour (0x40) is only a handle: no RGB value follows
        if fl & 0xC0 == 0x80 {
            let rgb = r.bl();
            c = method(rgb, idx);
        }
        if fl & 0x20 != 0 {
            r.bl();
        }
        (c, fl & 0x40 != 0)
    }

    fn resolve(&self, t: u16) -> Option<u16> {
        if t >= 500 {
            return match self.classes.get(&t).map(|s| s.as_str()) {
                Some("LWPOLYLINE") => Some(77),
                // a table starts like a block reference to the block that draws it
                Some("ACAD_TABLE") => Some(7),
                _ => None,
            };
        }
        matches!(t, 1 | 2 | 7 | 8 | 10..=26 | 28 | 29 | 31 | 32 | 35 | 36 | 44 | 45 | 49 | 51 | 77).then_some(t)
    }

    fn object(&self, addr: usize, handle: u64) -> Option<Obj> {
        let v = self.v;
        let mut r = Bits::new(self.buf, addr * 8, v);
        let size = r.ms() as usize;
        if r.err || size < 2 {
            return None;
        }
        let mut hpos;
        let base;
        let raw_type;
        if v >= 24 {
            let hsize = r.umc() as usize;
            base = r.pos;
            if hsize > size * 8 {
                return None;
            }
            hpos = base + size * 8 - hsize;
            r.end = (base + size * 8).min(r.end);
            raw_type = r.bot();
        } else {
            base = r.pos;
            hpos = 0;
            r.end = (base + size * 8).min(r.end);
            raw_type = r.bs();
        }
        let obj_end = r.end;
        let Some(typ) = self.resolve(raw_type) else { return Some(Obj::Other) };
        if (15..24).contains(&v) {
            hpos = base + r.rl() as usize;
        }
        r.h(); // own handle (the object map's is used)
        let mut rep = 0u64;
        loop {
            // extended entity data
            let n = r.bs() as usize;
            if n == 0 || r.err {
                break;
            }
            r.h();
            if typ == 49 && n == 12 {
                // AcDbBlockRepBTag: 70 = 1, 5 = handle of the dynamic block
                let b: Vec<u8> = (0..12).map(|_| r.rc()).collect();
                if b[0..4] == [70, 1, 0, 5] {
                    rep = b[4..12].iter().fold(0, |a, x| (a << 8) | *x as u64);
                }
            } else {
                r.skip(n * 8);
            }
        }
        if r.err {
            return None;
        }
        if typ == 49 || typ == 51 {
            if v <= 14 {
                hpos = base + r.rl() as usize;
            }
            r.bl();
            if v >= 18 {
                r.b();
            }
            if v >= 27 {
                r.b();
            }
            let mut s = if v >= 21 { string_stream(self.buf, hpos, obj_end, v) } else { None };
            let name = self.text(&mut r, &mut s);
            // 64-flag, xref index (not stored from 2007 on), xref-dependent
            r.b();
            if v < 21 {
                r.bs();
            }
            r.b();
            let o = if typ == 49 {
                r.b();
                r.b();
                let xref = r.b();
                let overlaid = r.b();
                if v >= 15 {
                    r.b();
                }
                if v >= 18 {
                    r.bl();
                }
                let b = r.bd3();
                Obj::BlockHdr { name, base: p2(b), xref: xref || overlaid, rep }
            } else {
                let (frozen, off) = if v <= 14 {
                    // frozen, off (0 on every visible layer; "off" is mostly the
                    // negative colour below), frozen in new viewports, locked
                    let f = r.b();
                    let off = r.b();
                    r.b();
                    r.b();
                    (f, off)
                } else {
                    let f = r.bs();
                    (f & 1 != 0, f & 2 != 0)
                };
                let (color, neg) = self.cmc(&mut r, &mut s);
                Obj::Layer(RawLayer { name, color, on: !frozen && !off && !neg })
            };
            return if r.err { None } else { Some(o) };
        }

        // --- common entity data
        if r.b() {
            let g = if v >= 24 { r.bll() as usize } else { r.rl() as usize };
            r.skip(g.saturating_mul(8));
        }
        if v <= 14 {
            hpos = base + r.rl() as usize;
        }
        let entmode = r.bb();
        let nreact = r.bl() as usize;
        let xdic_missing = v >= 18 && r.b();
        if v >= 27 {
            r.b();
        }
        let bylayer_lt = v <= 14 && r.b();
        let nolinks = if v <= 15 { r.b() } else { true };
        let (color, book) = self.enc(&mut r);
        r.bd();
        let (ltf, psf) = if v >= 15 { (r.bb(), r.bb()) } else { (0, 0) };
        let matf = if v >= 21 {
            let m = r.bb();
            r.rc();
            m
        } else {
            0
        };
        let vs = if v >= 24 { [r.b(), r.b(), r.b()] } else { [false; 3] };
        let mut invisible = r.bs() & 1 != 0;
        if v >= 15 {
            r.rc();
        }
        if r.err || hpos > obj_end {
            return None;
        }
        let mut s = if v >= 21 { string_stream(self.buf, hpos, obj_end, v) } else { None };
        let mut flip = false;
        let kind = self.ent_data(typ, &mut r, &mut s, &mut flip, &mut invisible)?;
        if r.err {
            return None;
        }

        // --- handles
        let mut h = Bits::new(self.buf, hpos, v);
        h.end = obj_end;
        let owner = if entmode == 0 { h.hr(handle) } else { 0 };
        for _ in 0..nreact.min(4096) {
            h.hr(handle);
        }
        if !xdic_missing {
            h.hr(handle);
        }
        let mut layer = 0;
        if v <= 14 {
            layer = h.hr(handle);
            if !bylayer_lt {
                h.hr(handle);
            }
        }
        let mut next = 0;
        if v <= 15 && !nolinks {
            h.hr(handle);
            next = h.hr(handle);
        }
        if v >= 18 && book {
            h.hr(handle);
        }
        if v >= 15 {
            layer = h.hr(handle);
            if ltf == 3 {
                h.hr(handle);
            }
        }
        if v >= 21 && matf == 3 {
            h.hr(handle);
        }
        if v >= 15 && psf == 3 {
            h.hr(handle);
        }
        if v >= 24 {
            for f in vs {
                if f {
                    h.hr(handle);
                }
            }
        }
        let kind = match kind {
            Kind::Insert { p, sx, sy, rot, cols, rows, dx, dy, .. } => Kind::Insert { block: h.hr(handle), p, sx, sy, rot, cols, rows, dx, dy },
            Kind::Dim { .. } => {
                h.hr(handle);
                Kind::Dim { block: h.hr(handle) }
            }
            Kind::Poly { closed, mode, nowned, .. } => {
                if v <= 15 {
                    let first = h.hr(handle);
                    let last = h.hr(handle);
                    Kind::Poly { closed, mode, nowned, owned: vec![], first, last }
                } else {
                    let owned = (0..nowned.min(LIMIT)).map(|_| h.hr(handle)).collect();
                    Kind::Poly { closed, mode, nowned, owned, first: 0, last: 0 }
                }
            }
            k => k,
        };
        if h.err {
            layer = 0;
        }
        let aux = matches!(typ, 28 | 31 | 32 | 45);
        Some(Obj::Ent(EntRec { handle, entmode, owner, layer, color, invisible, next, flip, kind, aux }))
    }

    /// (raw type, size) of the object at an address, for diagnostics.
    fn type_at(&self, addr: usize) -> (u16, usize) {
        let mut r = Bits::new(self.buf, addr * 8, self.v);
        let size = r.ms() as usize;
        if self.v >= 24 {
            r.umc();
            (r.bot(), size)
        } else {
            (r.bs(), size)
        }
    }

    fn ent_data(&self, typ: u16, r: &mut Bits, s: &mut Option<Bits>, flip: &mut bool, invisible: &mut bool) -> Option<Kind> {
        let v = self.v;
        Some(match typ {
            19 => {
                // LINE
                if v <= 14 {
                    let a = r.bd3();
                    let b = r.bd3();
                    Kind::Ent(Ent::Line(p2(a), p2(b)))
                } else {
                    let zz = r.b();
                    let x0 = r.rd();
                    let x1 = r.dd(x0);
                    let y0 = r.rd();
                    let y1 = r.dd(y0);
                    if !zz {
                        let z0 = r.rd();
                        r.dd(z0);
                    }
                    Kind::Ent(Ent::Line([x0, y0], [x1, y1]))
                }
            }
            17 | 18 => {
                // ARC, CIRCLE
                let c = r.bd3();
                let rad = r.bd();
                r.bt();
                let ex = r.be();
                *flip = ex[2] < 0.0;
                if typ == 17 {
                    let a0 = r.bd();
                    let a1 = r.bd();
                    Kind::Ent(Ent::Arc { c: p2(c), r: rad, a0, a1 })
                } else {
                    Kind::Ent(Ent::Circle { c: p2(c), r: rad })
                }
            }
            77 => {
                // LWPOLYLINE
                let fl = r.bs();
                if fl & 4 != 0 {
                    r.bd();
                }
                if fl & 8 != 0 {
                    r.bd();
                }
                if fl & 2 != 0 {
                    r.bd();
                }
                if fl & 1 != 0 {
                    let ex = r.bd3();
                    *flip = ex[2] < 0.0;
                }
                let np = r.bl() as usize;
                let nb = if fl & 16 != 0 { r.bl() as usize } else { 0 };
                if v >= 24 && fl & 1024 != 0 {
                    r.bl();
                }
                if fl & 32 != 0 {
                    r.bl();
                }
                if np > LIMIT || nb > LIMIT || r.err {
                    return None;
                }
                let mut pts: Vec<[f64; 2]> = Vec::with_capacity(np);
                for k in 0..np {
                    if v <= 14 || k == 0 {
                        pts.push(r.rd2());
                    } else {
                        let pr = pts[k - 1];
                        let x = r.dd(pr[0]);
                        let y = r.dd(pr[1]);
                        pts.push([x, y]);
                    }
                    if r.err {
                        return None;
                    }
                }
                let bulges = (0..nb).map(|_| r.bd()).collect();
                Kind::Ent(Ent::Poly { pts, bulges, closed: fl & 512 != 0 })
            }
            15 => {
                // POLYLINE_2D
                let fl = r.bs();
                r.bs();
                r.bd();
                r.bd();
                r.bt();
                r.bd();
                let ex = r.be();
                *flip = ex[2] < 0.0;
                let nowned = if v >= 18 { r.bl() as usize } else { 0 };
                Kind::Poly { closed: fl & 1 != 0, mode: 0, nowned, owned: vec![], first: 0, last: 0 }
            }
            16 => {
                // POLYLINE_3D
                r.rc();
                let cf = r.rc();
                let nowned = if v >= 18 { r.bl() as usize } else { 0 };
                Kind::Poly { closed: cf & 1 != 0, mode: 1, nowned, owned: vec![], first: 0, last: 0 }
            }
            29 => {
                // POLYLINE_PFACE
                r.bs();
                r.bs();
                let nowned = if v >= 18 { r.bl() as usize } else { 0 };
                Kind::Poly { closed: false, mode: 2, nowned, owned: vec![], first: 0, last: 0 }
            }
            10 => {
                // VERTEX_2D
                let fl = r.rc();
                let p = r.bd3();
                let sw = r.bd();
                if sw >= 0.0 {
                    r.bd();
                }
                let bulge = r.bd();
                Kind::Vertex { p: p2(p), bulge, flags: fl }
            }
            11..=13 => {
                let fl = r.rc();
                let p = r.bd3();
                Kind::Vertex { p: p2(p), bulge: 0.0, flags: fl }
            }
            14 => {
                let a = r.bs() as i16 as i32;
                let b = r.bs() as i16 as i32;
                let c = r.bs() as i16 as i32;
                let d = r.bs() as i16 as i32;
                Kind::Face([a, b, c, d])
            }
            1 | 2 => {
                // TEXT, ATTRIB
                let (ins, aln, ex, rot, h, txt, ha, va);
                if v <= 14 {
                    r.bd();
                    ins = r.rd2();
                    aln = r.rd2();
                    ex = r.bd3();
                    r.bd();
                    r.bd();
                    rot = r.bd();
                    h = r.bd();
                    r.bd();
                    txt = self.text(r, s);
                    r.bs();
                    ha = r.bs();
                    va = r.bs();
                } else {
                    let df = r.rc();
                    if df & 1 == 0 {
                        r.rd();
                    }
                    ins = r.rd2();
                    aln = if df & 2 == 0 {
                        let x = r.dd(ins[0]);
                        let y = r.dd(ins[1]);
                        [x, y]
                    } else {
                        ins
                    };
                    ex = r.be();
                    r.bt();
                    if df & 4 == 0 {
                        r.rd();
                    }
                    rot = if df & 8 == 0 { r.rd() } else { 0.0 };
                    h = r.rd();
                    if df & 0x10 == 0 {
                        r.rd();
                    }
                    txt = self.text(r, s);
                    if df & 0x20 == 0 {
                        r.bs();
                    }
                    ha = if df & 0x40 == 0 { r.bs() } else { 0 };
                    va = if df & 0x80 == 0 { r.bs() } else { 0 };
                }
                if typ == 2 {
                    if v >= 24 {
                        r.rc();
                    }
                    let single = if v >= 32 { r.rc() <= 1 } else { true };
                    if single {
                        self.text(r, s);
                        r.bs();
                        if r.rc() & 1 != 0 {
                            *invisible = true;
                        }
                    }
                }
                *flip = ex[2] < 0.0;
                let (p, ha, va) = text_place(ins, aln, ha as i64, va as i64);
                Kind::Ent(Ent::Text { p, h, rot, s: txt, ha, va })
            }
            7 | 8 => {
                // INSERT, MINSERT
                let p = r.bd3();
                let (sx, sy) = if v <= 14 {
                    let s3 = r.bd3();
                    (s3[0], s3[1])
                } else {
                    match r.bb() {
                        3 => (1.0, 1.0),
                        1 => {
                            let y = r.dd(1.0);
                            r.dd(1.0);
                            (1.0, y)
                        }
                        2 => {
                            let x = r.rd();
                            (x, x)
                        }
                        _ => {
                            let x = r.rd();
                            let y = r.dd(x);
                            r.dd(x);
                            (x, y)
                        }
                    }
                };
                let rot = r.bd();
                let ex = r.bd3();
                let has_attribs = r.b();
                if v >= 18 && has_attribs {
                    r.bl();
                }
                let (cols, rows, dx, dy) = if typ == 8 {
                    let c = r.bs() as u32;
                    let rw = r.bs() as u32;
                    let dx = r.bd();
                    (c, rw, dx, r.bd())
                } else {
                    (1, 1, 0.0, 0.0)
                };
                *flip = ex[2] < 0.0;
                Kind::Insert { block: 0, p: p2(p), sx, sy, rot, cols, rows, dx, dy }
            }
            20..=26 => {
                // DIMENSION: drawn from its anonymous block
                if v >= 24 {
                    r.rc();
                }
                let ex = r.bd3();
                *flip = ex[2] < 0.0;
                Kind::Dim { block: 0 }
            }
            28 => {
                // 3DFACE
                let c: [[f64; 2]; 4] = if v <= 14 {
                    let a = p2(r.bd3());
                    let b = p2(r.bd3());
                    let c = p2(r.bd3());
                    [a, b, c, p2(r.bd3())]
                } else {
                    r.b();
                    let zz = r.b();
                    let x1 = r.rd();
                    let y1 = r.rd();
                    let z1 = if zz { 0.0 } else { r.rd() };
                    let x2 = r.dd(x1);
                    let y2 = r.dd(y1);
                    let z2 = r.dd(z1);
                    let x3 = r.dd(x2);
                    let y3 = r.dd(y2);
                    let z3 = r.dd(z2);
                    let x4 = r.dd(x3);
                    let y4 = r.dd(y3);
                    r.dd(z3);
                    [[x1, y1], [x2, y2], [x3, y3], [x4, y4]]
                };
                Kind::Ent(Ent::Poly { pts: super::dedup(c.to_vec()), bulges: vec![], closed: true })
            }
            31 | 32 => {
                // SOLID, TRACE
                r.bt();
                r.bd();
                let a = r.rd2();
                let b = r.rd2();
                let c = r.rd2();
                let d = r.rd2();
                let ex = r.be();
                *flip = ex[2] < 0.0;
                Kind::Ent(Ent::Poly { pts: super::dedup(vec![a, b, d, c]), bulges: vec![], closed: true })
            }
            35 => {
                // ELLIPSE (points in world coordinates)
                let c = r.bd3();
                let m = r.bd3();
                let ex = r.bd3();
                let ratio = r.bd();
                let t0 = r.bd();
                let t1 = r.bd();
                Kind::Ent(Ent::Ellipse { c: p2(c), major: p2(m), ratio: if ex[2] < 0.0 { -ratio } else { ratio }, t0, t1 })
            }
            36 => {
                // SPLINE
                let mut sc = r.bl();
                if v >= 27 {
                    let sf = r.bl();
                    let kp = r.bl();
                    if sf & 1 != 0 {
                        sc = 2;
                    }
                    if kp == 15 {
                        sc = 1;
                    }
                }
                let degree = r.bl() as usize;
                if sc & 1 != 0 {
                    r.b();
                    let closed = r.b();
                    r.b();
                    r.bd();
                    r.bd();
                    let nk = r.bl() as usize;
                    let nc = r.bl() as usize;
                    let w = r.b();
                    if nk > LIMIT || nc > LIMIT || r.err {
                        return None;
                    }
                    let knots = (0..nk).map(|_| r.bd()).collect();
                    let mut ctrl = Vec::with_capacity(nc);
                    let mut weights = vec![];
                    for _ in 0..nc {
                        ctrl.push(p2(r.bd3()));
                        if w {
                            weights.push(r.bd());
                        }
                    }
                    Kind::Ent(Ent::Spline { degree, knots, ctrl, weights, fit: vec![], closed })
                } else {
                    r.bd();
                    r.bd3();
                    r.bd3();
                    let n = r.bl() as usize;
                    if n > LIMIT || r.err {
                        return None;
                    }
                    let fit = (0..n).map(|_| p2(r.bd3())).collect();
                    Kind::Ent(Ent::Spline { degree, knots: vec![], ctrl: vec![], weights: vec![], fit, closed: false })
                }
            }
            44 => {
                // MTEXT (points in world coordinates)
                let ins = r.bd3();
                r.bd3();
                let xd = r.bd3();
                r.bd();
                if v >= 21 {
                    r.bd();
                }
                let h = r.bd();
                let att = r.bs().clamp(1, 9) as u8;
                r.bs();
                r.bd();
                r.bd();
                let txt = self.text(r, s);
                Kind::Ent(Ent::Text { p: p2(ins), h, rot: xd[1].atan2(xd[0]), s: txt, ha: (att - 1) % 3, va: [3, 2, 1][((att - 1) / 3) as usize] })
            }
            45 => {
                // LEADER
                r.b();
                r.bs();
                r.bs();
                let n = r.bl() as usize;
                if n > LIMIT || r.err {
                    return None;
                }
                let pts = (0..n).map(|_| p2(r.bd3())).collect();
                Kind::Ent(Ent::Poly { pts, bulges: vec![], closed: false })
            }
            _ => return None,
        })
    }
}

/// Vertex order of an R13–R2000 polyline: follow the entity links from the first vertex.
fn chain(poly: u64, first: u64, last: u64, kids: &HashMap<u64, Vec<u64>>, by: &HashMap<u64, usize>, ents: &[EntRec]) -> Vec<u64> {
    let list = kids.get(&poly).cloned().unwrap_or_default();
    if first == 0 {
        return list;
    }
    let pos: HashMap<u64, usize> = list.iter().enumerate().map(|(i, h)| (*h, i)).collect();
    let mut out = vec![];
    let mut seen = HashSet::new();
    let mut cur = first;
    while cur != 0 && seen.insert(cur) && out.len() <= list.len() {
        out.push(cur);
        if cur == last {
            break;
        }
        let nx = by.get(&cur).map(|&i| ents[i].next).unwrap_or(0);
        cur = if nx != 0 { nx } else { pos.get(&cur).and_then(|&i| list.get(i + 1)).copied().unwrap_or(0) };
    }
    if out.last() != Some(&last) || out.len() < 2 {
        list
    } else {
        out
    }
}

fn poly_ents(closed: bool, mode: u8, order: &[u64], by: &HashMap<u64, usize>, ents: &[EntRec], out: &mut Vec<Ent>) {
    let get = |h: &u64| by.get(h).map(|&i| &ents[i].kind);
    if mode == 2 {
        let pts: Vec<[f64; 2]> = order
            .iter()
            .filter_map(|h| match get(h) {
                Some(Kind::Vertex { p, .. }) => Some(*p),
                _ => None,
            })
            .collect();
        for h in order {
            if let Some(Kind::Face(ix)) = get(h) {
                let poly: Vec<[f64; 2]> = ix.iter().filter(|k| **k != 0).filter_map(|k| pts.get(k.unsigned_abs() as usize - 1).copied()).collect();
                if poly.len() >= 2 {
                    out.push(Ent::Poly { pts: poly, bulges: vec![], closed: true });
                }
            }
        }
        return;
    }
    let mut pts = vec![];
    let mut bulges = vec![];
    for h in order {
        if let Some(Kind::Vertex { p, bulge, flags }) = get(h) {
            if flags & 16 != 0 {
                continue;
            }
            pts.push(*p);
            bulges.push(*bulge);
        }
    }
    if pts.len() >= 2 {
        out.push(Ent::Poly { pts, bulges, closed });
    }
}

pub fn read(d: &[u8]) -> Result<RawDrawing, CadError> {
    if d.len() < 0x100 {
        return Err(CadError::Broken("file too short".into()));
    }
    let ver = String::from_utf8_lossy(&d[0..6]).to_string();
    let v: u32 = match ver.as_str() {
        "AC1012" => 13,
        "AC1014" => 14,
        "AC1015" => 15,
        "AC1018" => 18,
        "AC1021" => 21,
        "AC1024" => 24,
        "AC1027" => 27,
        "AC1032" => 32,
        _ => return Err(CadError::Version(ver)),
    };
    let cp = u16::from_le_bytes([d[0x13], d[0x14]]);
    let maint = d[0x0B];
    let debug = std::env::var_os("PLANBOM_DEBUG").is_some();
    let mut classes = HashMap::new();
    let mut units = HeadUnits::default();
    let mut metric = None;
    let (objs, map): (Cow<[u8]>, Cow<[u8]>) = if v <= 15 {
        let locs = locators(d);
        let &(_, ms, ml) = locs.iter().find(|l| l.0 == 2).ok_or_else(|| CadError::Broken("object map".into()))?;
        if let Some(&(_, cs, _)) = locs.iter().find(|l| l.0 == 1) {
            classes = read_classes(d, cs, v, cp);
        }
        if let Some(b) = locs.iter().find(|l| l.0 == 0).and_then(|l| d.get(l.1..)) {
            units = header_units(b, v, maint);
        }
        if let Some(b) = locs.iter().find(|l| l.0 == 4).and_then(|l| d.get(l.1..)) {
            metric = template_metric(b);
        }
        let m = d.get(ms..(ms + ml).min(d.len())).ok_or_else(|| CadError::Broken("object map".into()))?;
        (Cow::Borrowed(d), Cow::Borrowed(m))
    } else {
        let want = ["AcDb:Handles", "AcDb:AcDbObjects", "AcDb:Header", "AcDb:Classes", "AcDb:Template"];
        let mut s = if v == 21 { sections_2007(d, &want)? } else { sections_2004(d, &want)? };
        if debug {
            for (k, b) in &s {
                eprintln!("  section {k}: {} bytes, starts {:02X?}", b.len(), &b[..b.len().min(8)]);
            }
        }
        if let Some(b) = s.get("AcDb:Header") {
            units = header_units(b, v, maint);
        }
        if let Some(b) = s.get("AcDb:Classes") {
            classes = read_classes_2004(b, v, maint);
        }
        metric = s.get("AcDb:Template").and_then(|b| template_metric(b));
        let m = s.remove("AcDb:Handles").ok_or_else(|| CadError::Broken("object map".into()))?;
        let o = s.remove("AcDb:AcDbObjects").ok_or_else(|| CadError::Broken("objects".into()))?;
        (Cow::Owned(o), Cow::Owned(m))
    };
    let entries = read_map(&map);
    let rd = Reader { v, buf: &objs, cp, classes };

    let mut layers: HashMap<u64, RawLayer> = HashMap::new();
    let mut bhs: HashMap<u64, (String, [f64; 2], bool)> = HashMap::new();
    let mut reps: Vec<(u64, u64)> = vec![];
    let mut ents: Vec<EntRec> = Vec::new();
    let mut failed = 0;
    if debug {
        let mut seen: HashMap<String, usize> = HashMap::new();
        for &(_, off) in entries.iter().filter(|e| e.1 >= 0 && (e.1 as usize) < objs.len()) {
            let t = rd.type_at(off as usize).0;
            if rd.resolve(t).is_none() {
                *seen.entry(rd.classes.get(&t).cloned().unwrap_or_else(|| format!("type {t}"))).or_default() += 1;
            }
        }
        let mut seen: Vec<_> = seen.into_iter().collect();
        seen.sort_by(|a, b| b.1.cmp(&a.1));
        eprintln!("  units {:?} metric {:?} maint {} classes {} not drawn: {:?}", units, metric, maint, rd.classes.len(), seen);
    }
    for &(h, off) in &entries {
        if off < 0 || off as usize >= objs.len() {
            failed += 1;
            continue;
        }
        match rd.object(off as usize, h) {
            Some(Obj::Layer(l)) => {
                layers.insert(h, l);
            }
            Some(Obj::BlockHdr { name, base, xref, rep }) => {
                bhs.insert(h, (name, base, xref));
                if rep != 0 {
                    reps.push((h, rep));
                }
            }
            Some(Obj::Ent(e)) => ents.push(e),
            Some(Obj::Other) => {}
            None => {
                failed += 1;
                if debug {
                    let (t, size) = rd.type_at(off as usize);
                    let o = off as usize;
                    eprintln!("  failed object {:X}: type {} {:?}, {} bytes {:02X?}", h, t, rd.classes.get(&t), size, &objs[o..(o + size + 4).min(objs.len())]);
                }
            }
        }
    }
    // variants of a dynamic block are stored as anonymous blocks: show the real name
    for (h, rep) in reps {
        let named = |x: u64| bhs.get(&x).map(|b| b.0.clone()).filter(|n| !n.is_empty() && !n.starts_with('*'));
        let name = named(rep).or_else(|| named(rep.swap_bytes()));
        if let (Some(n), Some(b)) = (name, bhs.get_mut(&h)) {
            if b.0.to_ascii_uppercase().starts_with("*U") {
                b.0 = n;
            }
        }
    }
    // DWG calls every anonymous block "*U": keep different ones apart
    for (h, b) in bhs.iter_mut() {
        if b.0.eq_ignore_ascii_case("*U") {
            b.0 = format!("*U{h:X}");
        }
    }

    if debug {
        eprintln!("  map {} entities {} layers {} blocks {} failed {}", entries.len(), ents.len(), layers.len(), bhs.len(), failed);
        for &(h, off) in entries.iter().take(6) {
            let o = off.max(0) as usize;
            eprintln!("  handle {:X} at {} bytes {:02X?}", h, off, &objs[o.min(objs.len())..(o + 12).min(objs.len())]);
        }
        for (h, l) in &layers {
            eprintln!("  layer {:X} {:?} {:?} on={}", h, l.name, l.color, l.on);
        }
        for (h, b) in &bhs {
            eprintln!("  block {:X} {:?} base {:?} xref={}", h, b.0, b.1, b.2);
        }
    }
    let key = |h: u64| format!("#{:X}", h);
    let mut raw = RawDrawing { version: format!("DWG {}", release_name(&ver)), insunits: units.insunits, lunits: units.lunits, metric, ..Default::default() };
    raw.info = format!("map {} entities {} layers {} blocks {} failed {}", entries.len(), ents.len(), layers.len(), bhs.len(), failed);
    for (h, l) in layers {
        raw.layers.insert(key(h), l);
    }
    for (h, (name, base, xref)) in &bhs {
        if !*xref {
            raw.blocks.insert(key(*h), Block { name: name.clone(), base: *base, ents: vec![] });
        }
    }
    let by: HashMap<u64, usize> = ents.iter().enumerate().map(|(i, e)| (e.handle, i)).collect();
    let mut kids: HashMap<u64, Vec<u64>> = HashMap::new();
    for e in &ents {
        if e.entmode == 0 && matches!(e.kind, Kind::Vertex { .. } | Kind::Face(_)) {
            kids.entry(e.owner).or_default().push(e.handle);
        }
    }
    // model space (None), a block (Some(handle)), or not drawn
    let space = |e: &EntRec| -> Option<Option<u64>> {
        let mut cur = e;
        for _ in 0..6 {
            match cur.entmode {
                2 => return Some(None),
                0 => {
                    if let Some((name, _, xref)) = bhs.get(&cur.owner) {
                        let n = name.to_ascii_uppercase();
                        if n == "*MODEL_SPACE" {
                            return Some(None);
                        }
                        if n.starts_with("*PAPER_SPACE") || *xref {
                            return None;
                        }
                        return Some(Some(cur.owner));
                    }
                    cur = &ents[*by.get(&cur.owner)?];
                }
                _ => return None,
            }
        }
        None
    };
    for e in &ents {
        if e.invisible {
            continue;
        }
        let mut list: Vec<Ent> = vec![];
        match &e.kind {
            Kind::Ent(x) => list.push(x.clone()),
            Kind::Insert { block, p, sx, sy, rot, cols, rows, dx, dy } => {
                list.push(Ent::Insert { block: key(*block), p: *p, sx: *sx, sy: *sy, rot: *rot, cols: *cols, rows: *rows, dx: *dx, dy: *dy })
            }
            Kind::Dim { block } => list.push(Ent::Insert { block: key(*block), p: [0.0, 0.0], sx: 1.0, sy: 1.0, rot: 0.0, cols: 1, rows: 1, dx: 0.0, dy: 0.0 }),
            Kind::Poly { closed, mode, owned, first, last, .. } => {
                let order = if owned.is_empty() { chain(e.handle, *first, *last, &kids, &by, &ents) } else { owned.clone() };
                poly_ents(*closed, *mode, &order, &by, &ents, &mut list);
            }
            Kind::Vertex { .. } | Kind::Face(_) => continue,
        }
        let Some(sp) = space(e) else { continue };
        let target = match sp {
            None => &mut raw.model,
            Some(b) => match raw.blocks.get_mut(&key(b)) {
                Some(bl) => &mut bl.ents,
                None => continue,
            },
        };
        for x in list {
            target.push(RawEnt { ent: x, layer: key(e.layer), color: e.color, flip: e.flip, aux: e.aux });
        }
    }
    if raw.model.is_empty() {
        return Err(CadError::Empty);
    }
    Ok(raw)
}
