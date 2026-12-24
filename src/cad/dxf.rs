//! DXF reader, ASCII and binary (R12 … 2018).

use super::{text_place, Block, CadError, Color, Ent, RawDrawing, RawEnt, RawLayer};
use std::collections::HashMap;

type G<'a> = [(i32, &'a str)];

fn num(v: &str) -> f64 {
    v.trim().parse::<f64>().unwrap_or(0.0)
}

fn int(v: &str) -> i64 {
    let t = v.trim();
    t.parse::<i64>().unwrap_or_else(|_| t.parse::<f64>().map(|f| f as i64).unwrap_or(0))
}

fn get<'a>(g: &G<'a>, code: i32) -> Option<&'a str> {
    g.iter().find(|p| p.0 == code).map(|p| p.1)
}

fn f(g: &G, code: i32, def: f64) -> f64 {
    get(g, code).map(num).unwrap_or(def)
}

fn i(g: &G, code: i32, def: i64) -> i64 {
    get(g, code).map(int).unwrap_or(def)
}

fn pt(g: &G, code: i32, def: [f64; 2]) -> [f64; 2] {
    [f(g, code, def[0]), f(g, code + 10, def[1])]
}

fn color_of(g: &G) -> Color {
    if let Some(v) = get(g, 420) {
        let c = int(v) as u32;
        return Color::Rgb((c >> 16) as u8, (c >> 8) as u8, c as u8);
    }
    match get(g, 62).map(int) {
        Some(0) => Color::ByBlock,
        Some(n) if (1..=255).contains(&n.abs()) => Color::Aci(n.unsigned_abs() as u8),
        _ => Color::ByLayer,
    }
}

/// Pick the text decoder: UTF-8 (2007+), else the code page named in the header.
fn decode(data: &[u8]) -> String {
    let data = data.strip_prefix(&[0xEF, 0xBB, 0xBF][..]).unwrap_or(data);
    if let Ok(s) = std::str::from_utf8(data) {
        return s.to_string();
    }
    decode_cp(data, &find_codepage(data).unwrap_or_default())
}

/// Decode text in a named code page ("" = unknown: Korean if it fits, else Western).
fn decode_cp(data: &[u8], cp: &str) -> String {
    use encoding_rs::*;
    let enc = match cp.to_ascii_uppercase().as_str() {
        "ANSI_949" | "ANSI_1361" => EUC_KR,
        "ANSI_932" => SHIFT_JIS,
        "ANSI_936" => GBK,
        "ANSI_950" => BIG5,
        "ANSI_1250" => WINDOWS_1250,
        "ANSI_1251" => WINDOWS_1251,
        "ANSI_1253" => WINDOWS_1253,
        "ANSI_1254" => WINDOWS_1254,
        "ANSI_1255" => WINDOWS_1255,
        "ANSI_1256" => WINDOWS_1256,
        "ANSI_1257" => WINDOWS_1257,
        "ANSI_1258" => WINDOWS_1258,
        "ANSI_874" => WINDOWS_874,
        "" => {
            let (s, _, bad) = EUC_KR.decode(data);
            if !bad {
                return s.into_owned();
            }
            WINDOWS_1252
        }
        _ => WINDOWS_1252,
    };
    enc.decode(data).0.into_owned()
}

/// First bytes of a binary DXF file.
pub const BINARY_HEAD: &[u8] = b"AutoCAD Binary DXF\r\n\x1a\0";

/// Groups of a binary DXF as (code, text) pairs, the same as the lines of an ASCII DXF.
fn binary_pairs(d: &[u8]) -> Result<Vec<(i32, String)>, CadError> {
    enum Val<'a> {
        Str(&'a [u8]),
        Num(String),
    }
    let mut k = BINARY_HEAD.len();
    // group codes take one byte up to R12 (255: a two-byte code follows), two bytes later
    let wide = d.get(k + 1) == Some(&0);
    let mut raw: Vec<(i32, Val)> = vec![];
    while k < d.len() {
        let code = if wide {
            let Some(b) = d.get(k..k + 2) else { break };
            k += 2;
            i16::from_le_bytes([b[0], b[1]]) as i32
        } else if d[k] == 255 {
            let Some(b) = d.get(k + 1..k + 3) else { break };
            k += 3;
            i16::from_le_bytes([b[0], b[1]]) as i32
        } else {
            k += 1;
            d[k - 1] as i32
        };
        let size = match code {
            10..=59 | 110..=149 | 160..=169 | 210..=239 | 460..=469 | 1010..=1059 => 8,
            60..=79 | 170..=179 | 270..=289 | 370..=389 | 400..=409 | 1060..=1070 => 2,
            90..=99 | 420..=429 | 440..=459 | 1071 => 4,
            290..=299 => 1,
            310..=319 | 1004 => {
                k += 1 + d.get(k).copied().unwrap_or(0) as usize;
                raw.push((code, Val::Num(String::new())));
                continue;
            }
            _ => 0,
        };
        if size == 0 {
            let n = d[k.min(d.len())..].iter().position(|c| *c == 0).ok_or_else(|| CadError::Broken("binary DXF text".into()))?;
            let s = &d[k..k + n];
            k += n + 1;
            let end = code == 0 && s == b"EOF";
            raw.push((code, Val::Str(s)));
            if end {
                break;
            }
            continue;
        }
        let Some(b) = d.get(k..k + size) else { break };
        k += size;
        raw.push((
            code,
            Val::Num(match size {
                1 => b[0].to_string(),
                2 => i16::from_le_bytes([b[0], b[1]]).to_string(),
                4 => i32::from_le_bytes([b[0], b[1], b[2], b[3]]).to_string(),
                _ => {
                    let q = [b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]];
                    if (160..=169).contains(&code) {
                        i64::from_le_bytes(q).to_string()
                    } else {
                        f64::from_le_bytes(q).to_string()
                    }
                }
            }),
        ));
    }
    let cp = raw
        .windows(2)
        .find(|w| matches!(&w[0], (9, Val::Str(s)) if *s == b"$DWGCODEPAGE"))
        .and_then(|w| match &w[1].1 {
            Val::Str(s) => Some(String::from_utf8_lossy(s).into_owned()),
            _ => None,
        })
        .unwrap_or_default();
    Ok(raw
        .into_iter()
        .map(|(c, v)| {
            let s = match v {
                Val::Num(s) => s,
                Val::Str(b) => match std::str::from_utf8(b) {
                    Ok(s) => s.to_string(),
                    Err(_) => decode_cp(b, &cp),
                },
            };
            (c, s)
        })
        .collect())
}

fn find_codepage(data: &[u8]) -> Option<String> {
    let key = b"$DWGCODEPAGE";
    let at = data.windows(key.len()).take(4_000_000).position(|w| w == key)?;
    let rest = &data[at + key.len()..(at + key.len() + 200).min(data.len())];
    let s = String::from_utf8_lossy(rest);
    let mut lines = s.lines().map(|l| l.trim()).filter(|l| !l.is_empty());
    let _code = lines.next()?;
    lines.next().map(|v| v.to_string())
}

fn pairs(text: &str) -> Result<Vec<(i32, &str)>, CadError> {
    let mut out = Vec::new();
    let mut lines = text.split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l));
    while let Some(c) = lines.next() {
        let ct = c.trim();
        if ct.is_empty() {
            continue;
        }
        let Some(v) = lines.next() else { break };
        let Ok(code) = ct.parse::<i32>() else {
            if out.len() < 4 {
                return Err(CadError::NotCad);
            }
            break;
        };
        let v = if code == 1 || code == 3 { v } else { v.trim() };
        out.push((code, v));
        if code == 0 && v == "EOF" {
            break;
        }
    }
    Ok(out)
}

pub fn read(data: &[u8]) -> Result<RawDrawing, CadError> {
    let (text, bin);
    let p: Vec<(i32, &str)> = if data.starts_with(BINARY_HEAD) {
        bin = binary_pairs(data)?;
        bin.iter().map(|(c, s)| (*c, s.as_str())).collect()
    } else {
        text = decode(data);
        pairs(&text)?
    };
    if !p.iter().any(|x| *x == (0, "SECTION")) {
        return Err(CadError::NotCad);
    }
    let mut out = RawDrawing::default();
    out.version = "DXF".into();
    let mut recs = Records::default();
    let mut k = 0;
    while k < p.len() {
        if p[k] == (0, "SECTION") {
            let name = p.get(k + 1).filter(|x| x.0 == 2).map(|x| x.1).unwrap_or("");
            k += 2;
            k = match name {
                "HEADER" => header(&p, k, &mut out),
                "TABLES" => tables(&p, k, &mut out, &mut recs),
                "BLOCKS" => blocks(&p, k, &mut out),
                "ENTITIES" => {
                    let (ents, j) = entities(&p, k, "ENDSEC", true);
                    out.model = ents;
                    j
                }
                _ => {
                    while k < p.len() && p[k] != (0, "ENDSEC") {
                        k += 1;
                    }
                    k
                }
            };
        } else {
            k += 1;
        }
    }
    // variants of a dynamic block are stored as anonymous blocks: show the real name
    for (block, handle) in &recs.stands_for {
        if let (Some(n), Some(b)) = (recs.names.get(handle), out.blocks.get_mut(block)) {
            if !n.starts_with('*') && b.name.to_ascii_uppercase().starts_with("*U") {
                b.name = n.clone();
            }
        }
    }
    if out.model.is_empty() {
        return Err(CadError::Empty);
    }
    Ok(out)
}

/// Block records: names by handle, and the dynamic block each anonymous block stands for.
#[derive(Default)]
struct Records {
    names: HashMap<String, String>,
    stands_for: Vec<(String, String)>,
}

fn header(p: &[(i32, &str)], mut k: usize, out: &mut RawDrawing) -> usize {
    let mut var = "";
    while k < p.len() {
        let (c, v) = p[k];
        if c == 0 {
            return k;
        }
        match c {
            9 => var = v,
            70 if var == "$INSUNITS" => out.insunits = Some(int(v) as u16),
            70 if var == "$LUNITS" => out.lunits = Some(int(v) as u16),
            70 if var == "$MEASUREMENT" => out.metric = Some(int(v) != 0),
            1 if var == "$ACADVER" => out.version = format!("DXF {}", super::release_name(v.trim())),
            _ => {}
        }
        k += 1;
    }
    k
}

fn group_end(p: &[(i32, &str)], start: usize) -> usize {
    let mut j = start;
    while j < p.len() && p[j].0 != 0 {
        j += 1;
    }
    j
}

fn tables(p: &[(i32, &str)], mut k: usize, out: &mut RawDrawing, recs: &mut Records) -> usize {
    while k < p.len() {
        if p[k] == (0, "ENDSEC") {
            return k;
        }
        if p[k] == (0, "BLOCK_RECORD") {
            let j = group_end(p, k + 1);
            let g = &p[k + 1..j];
            if let (Some(h), Some(name)) = (get(g, 5), get(g, 2)) {
                recs.names.insert(h.to_ascii_uppercase(), name.to_string());
                let mut app = "";
                for &(c, v) in g {
                    match c {
                        1001 => app = v,
                        1005 if app == "AcDbBlockRepBTag" => recs.stands_for.push((name.to_string(), v.to_ascii_uppercase())),
                        _ => {}
                    }
                }
            }
            k = j;
            continue;
        }
        if p[k] == (0, "LAYER") {
            let j = group_end(p, k + 1);
            let g = &p[k + 1..j];
            if let Some(name) = get(g, 2) {
                let c = i(g, 62, 7);
                let color = match get(g, 420) {
                    Some(v) => {
                        let c = int(v) as u32;
                        Color::Rgb((c >> 16) as u8, (c >> 8) as u8, c as u8)
                    }
                    None => Color::Aci((c.unsigned_abs() as u8).max(1)),
                };
                let frozen = i(g, 70, 0) & 1 != 0;
                out.layers.insert(name.to_string(), RawLayer { name: name.to_string(), color, on: c >= 0 && !frozen });
            }
            k = j;
        } else {
            k += 1;
        }
    }
    k
}

fn blocks(p: &[(i32, &str)], mut k: usize, out: &mut RawDrawing) -> usize {
    while k < p.len() {
        if p[k] == (0, "ENDSEC") {
            return k;
        }
        if p[k] == (0, "BLOCK") {
            let j = group_end(p, k + 1);
            let g = &p[k + 1..j];
            let name = get(g, 2).or_else(|| get(g, 3)).unwrap_or("").to_string();
            let base = pt(g, 10, [0.0, 0.0]);
            let (ents, e) = entities(p, j, "ENDBLK", false);
            k = group_end(p, e + 1);
            if !name.is_empty() {
                out.blocks.insert(name.clone(), Block { name, base, ents });
            }
        } else {
            k += 1;
        }
    }
    k
}

/// Read entities until `0 <end>` (returns its index).
fn entities(p: &[(i32, &str)], mut k: usize, end: &str, model: bool) -> (Vec<RawEnt>, usize) {
    let mut out = Vec::new();
    while k < p.len() {
        let (c, v) = p[k];
        if c != 0 {
            k += 1;
            continue;
        }
        if v == end || v == "ENDSEC" || v == "EOF" {
            return (out, k);
        }
        let j = group_end(p, k + 1);
        let g = &p[k + 1..j];
        if model && i(g, 67, 0) == 1 {
            // paper space
            k = j;
            if v == "POLYLINE" {
                while k < p.len() && p[k].0 == 0 && (p[k].1 == "VERTEX" || p[k].1 == "SEQEND") {
                    k = group_end(p, k + 1);
                }
            }
            continue;
        }
        if v == "POLYLINE" {
            let mut verts: Vec<&G> = Vec::new();
            let mut e = j;
            while e < p.len() && p[e] == (0, "VERTEX") {
                let ve = group_end(p, e + 1);
                verts.push(&p[e + 1..ve]);
                e = ve;
            }
            if e < p.len() && p[e] == (0, "SEQEND") {
                e = group_end(p, e + 1);
            }
            out.extend(polyline(g, &verts));
            k = e;
            continue;
        }
        if let Some(x) = entity(v, g) {
            out.push(x);
        }
        k = j;
    }
    (out, k)
}

fn common(g: &G) -> (String, Color) {
    (get(g, 8).unwrap_or("0").to_string(), color_of(g))
}

fn polyline(g: &G, verts: &[&G]) -> Vec<RawEnt> {
    let flags = i(g, 70, 0);
    let (layer, color) = common(g);
    if flags & 16 != 0 || i(g, 60, 0) == 1 {
        return vec![];
    }
    if flags & 64 != 0 {
        // polyface mesh: vertices, then face records
        let pts: Vec<[f64; 2]> = verts.iter().filter(|v| i(v, 70, 0) & 64 != 0).map(|v| pt(v, 10, [0.0, 0.0])).collect();
        let mut out = vec![];
        for v in verts.iter().filter(|v| i(v, 70, 0) & 192 == 128) {
            let poly: Vec<[f64; 2]> = [71, 72, 73, 74]
                .iter()
                .map(|c| i(v, *c, 0))
                .filter(|k| *k != 0)
                .filter_map(|k| pts.get(k.unsigned_abs() as usize - 1).copied())
                .collect();
            if poly.len() >= 2 {
                out.push(RawEnt { ent: Ent::Poly { pts: poly, bulges: vec![], closed: true }, layer: layer.clone(), color, flip: false, aux: true });
            }
        }
        return out;
    }
    let mut pts = vec![];
    let mut bulges = vec![];
    for v in verts {
        if i(v, 70, 0) & 16 != 0 {
            continue;
        }
        pts.push(pt(v, 10, [0.0, 0.0]));
        bulges.push(f(v, 42, 0.0));
    }
    if pts.len() < 2 {
        return vec![];
    }
    let flip = flags & 8 == 0 && f(g, 230, 1.0) < 0.0;
    vec![RawEnt { ent: Ent::Poly { pts, bulges, closed: flags & 1 != 0 }, layer, color, flip, aux: false }]
}

fn xy_list(g: &G, cx: i32) -> Vec<[f64; 2]> {
    let mut pts: Vec<[f64; 2]> = vec![];
    for &(c, v) in g {
        if c == cx {
            pts.push([num(v), 0.0]);
        } else if c == cx + 10 {
            if let Some(p) = pts.last_mut() {
                p[1] = num(v);
            }
        }
    }
    pts
}

fn entity(kind: &str, g: &G) -> Option<RawEnt> {
    if i(g, 60, 0) == 1 {
        return None;
    }
    let (layer, color) = common(g);
    let neg_z = f(g, 230, 1.0) < 0.0;
    let o = [0.0, 0.0];
    let ent = match kind {
        "LINE" => Ent::Line(pt(g, 10, o), pt(g, 11, o)),
        "LWPOLYLINE" => {
            let mut pts: Vec<[f64; 2]> = vec![];
            let mut bulges: Vec<f64> = vec![];
            for &(c, v) in g {
                match c {
                    10 => {
                        pts.push([num(v), 0.0]);
                        bulges.push(0.0);
                    }
                    20 => {
                        if let Some(p) = pts.last_mut() {
                            p[1] = num(v);
                        }
                    }
                    42 => {
                        if let Some(b) = bulges.last_mut() {
                            *b = num(v);
                        }
                    }
                    _ => {}
                }
            }
            Ent::Poly { pts, bulges, closed: i(g, 70, 0) & 1 != 0 }
        }
        "ARC" => Ent::Arc { c: pt(g, 10, o), r: f(g, 40, 0.0), a0: f(g, 50, 0.0).to_radians(), a1: f(g, 51, 360.0).to_radians() },
        "CIRCLE" => Ent::Circle { c: pt(g, 10, o), r: f(g, 40, 0.0) },
        "ELLIPSE" => {
            let r = f(g, 40, 1.0);
            Ent::Ellipse { c: pt(g, 10, o), major: pt(g, 11, [1.0, 0.0]), ratio: if neg_z { -r } else { r }, t0: f(g, 41, 0.0), t1: f(g, 42, std::f64::consts::TAU) }
        }
        "SPLINE" => {
            let knots = g.iter().filter(|x| x.0 == 40).map(|x| num(x.1)).collect();
            let weights = g.iter().filter(|x| x.0 == 41).map(|x| num(x.1)).collect();
            Ent::Spline { degree: i(g, 71, 3).max(1) as usize, knots, ctrl: xy_list(g, 10), weights, fit: xy_list(g, 11), closed: i(g, 70, 0) & 1 != 0 }
        }
        "TEXT" | "ATTRIB" => {
            if kind == "ATTRIB" && i(g, 70, 0) & 1 != 0 {
                return None;
            }
            let ins = pt(g, 10, o);
            let aln = if get(g, 11).is_some() { pt(g, 11, ins) } else { ins };
            let va = i(g, if kind == "ATTRIB" { 74 } else { 73 }, 0);
            let (p, ha, va) = text_place(ins, aln, i(g, 72, 0), va);
            Ent::Text { p, h: f(g, 40, 2.5), rot: f(g, 50, 0.0).to_radians(), s: get(g, 1).unwrap_or("").to_string(), ha, va }
        }
        "MTEXT" => {
            let mut s = String::new();
            for &(c, v) in g {
                if c == 3 {
                    s.push_str(v);
                }
            }
            s.push_str(get(g, 1).unwrap_or(""));
            let rot = if get(g, 11).is_some() {
                let d = pt(g, 11, [1.0, 0.0]);
                d[1].atan2(d[0])
            } else {
                // the DXF reference says radians, AutoCAD writes degrees
                f(g, 50, 0.0).to_radians()
            };
            let att = i(g, 71, 1).clamp(1, 9) as u8;
            Ent::Text { p: pt(g, 10, o), h: f(g, 40, 2.5), rot, s, ha: (att - 1) % 3, va: [3, 2, 1][((att - 1) / 3) as usize] }
        }
        "INSERT" => Ent::Insert {
            block: get(g, 2)?.to_string(),
            p: pt(g, 10, o),
            sx: f(g, 41, 1.0),
            sy: f(g, 42, 1.0),
            rot: f(g, 50, 0.0).to_radians(),
            cols: i(g, 70, 1).max(1) as u32,
            rows: i(g, 71, 1).max(1) as u32,
            dx: f(g, 44, 0.0),
            dy: f(g, 45, 0.0),
        },
        "DIMENSION" => Ent::Insert { block: get(g, 2)?.to_string(), p: o, sx: 1.0, sy: 1.0, rot: 0.0, cols: 1, rows: 1, dx: 0.0, dy: 0.0 },
        "ACAD_TABLE" => {
            // drawn by an anonymous block at the insertion point, along the direction vector
            let dir = pt(g, 11, [1.0, 0.0]);
            Ent::Insert { block: get(g, 2)?.to_string(), p: pt(g, 10, o), sx: 1.0, sy: 1.0, rot: dir[1].atan2(dir[0]), cols: 1, rows: 1, dx: 0.0, dy: 0.0 }
        }
        "SOLID" | "TRACE" => {
            let c = pt(g, 12, o);
            let d = if get(g, 13).is_some() { pt(g, 13, c) } else { c };
            Ent::Poly { pts: super::dedup(vec![pt(g, 10, o), pt(g, 11, o), d, c]), bulges: vec![], closed: true }
        }
        "3DFACE" => {
            let c = pt(g, 12, o);
            let d = if get(g, 13).is_some() { pt(g, 13, c) } else { c };
            Ent::Poly { pts: super::dedup(vec![pt(g, 10, o), pt(g, 11, o), c, d]), bulges: vec![], closed: true }
        }
        "LEADER" => Ent::Poly { pts: xy_list(g, 10), bulges: vec![], closed: false },
        _ => return None,
    };
    let flip = neg_z && matches!(kind, "ARC" | "CIRCLE" | "LWPOLYLINE" | "TEXT" | "ATTRIB" | "INSERT" | "SOLID" | "TRACE" | "DIMENSION");
    let aux = matches!(kind, "SOLID" | "TRACE" | "3DFACE" | "LEADER");
    Some(RawEnt { ent, layer, color, flip, aux })
}
