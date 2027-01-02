//! Raster PNG underlay two-point scale calibration, NCC template symbol counting,
//! and revision diff / VE change-order analysis engine.
//! Pure Rust: compatible with both desktop and `wasm32`.

use crate::autoroute;
use crate::model::*;
use crate::schedule;
use eframe::egui::{self, Color32, Pos2, Stroke};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::Cursor;

// ---------------------------------------------------------------------------
// 1. Raster underlay & two-point scale calibration
// ---------------------------------------------------------------------------

/// Decoded RGBA8 raster sheet linked to plan coordinates (mm).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RasterSheet {
    pub name: String,
    pub width: u32,
    pub height: u32,
    /// Millimetres per pixel after two-point calibration.
    pub mm_per_px: f32,
    /// Plan-space origin (mm) mapped from pixel (0, 0).
    pub origin: P2,
    /// Opacity multiplier (0.0..=1.0).
    pub opacity: f32,
    /// Optional raw RGBA8 pixel buffer (skipped from JSON serialization).
    #[serde(skip)]
    pub rgba: Vec<u8>,
}

impl RasterSheet {
    pub fn new(name: impl Into<String>, width: u32, height: u32, rgba: Vec<u8>) -> Self {
        Self {
            name: name.into(),
            width,
            height,
            mm_per_px: 10.0,
            origin: p2(0.0, 0.0),
            opacity: 0.65,
            rgba,
        }
    }

    pub fn from_png_bytes(name: impl Into<String>, bytes: &[u8]) -> Result<Self, String> {
        let (width, height, rgba) = decode_png_rgba(bytes)?;
        Ok(Self::new(name, width, height, rgba))
    }

    /// Apply two-point scale calibration and store `mm_per_px`.
    pub fn calibrate(
        &mut self,
        px_a: [f32; 2],
        px_b: [f32; 2],
        real_mm: f32,
    ) -> Result<f32, String> {
        let s = calibrate_scale_two_points(px_a, px_b, real_mm)?;
        self.mm_per_px = s;
        Ok(s)
    }

    /// Convert pixel coordinate `[px_x, px_y]` (top-left origin, y down) to plan coordinate (mm, y up).
    pub fn px_to_model(&self, px: [f32; 2]) -> P2 {
        p2(
            self.origin.x + px[0] * self.mm_per_px,
            self.origin.y + (self.height as f32 - px[1]) * self.mm_per_px,
        )
    }

    /// Convert plan coordinate (mm, y up) to pixel coordinate `[px_x, px_y]` (top-left origin, y down).
    pub fn model_to_px(&self, pt: P2) -> [f32; 2] {
        let s = self.mm_per_px.max(1e-6);
        [
            (pt.x - self.origin.x) / s,
            self.height as f32 - (pt.y - self.origin.y) / s,
        ]
    }
}

/// Decode PNG bytes into `(width, height, rgba8_pixels)`.
/// Handles grayscale, grayscale+alpha, RGB, RGBA, indexed palette, and 16-bit PNGs.
pub fn decode_png_rgba(bytes: &[u8]) -> Result<(u32, u32, Vec<u8>), String> {
    let mut decoder = png::Decoder::new(Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder
        .read_info()
        .map_err(|e| format!("PNG 헤더 읽기 실패: {e}"))?;
    let buf_size = reader
        .output_buffer_size()
        .ok_or_else(|| "PNG 버퍼 크기 계산 실패".to_string())?;
    let mut buf = vec![0u8; buf_size];
    let info = reader
        .next_frame(&mut buf)
        .map_err(|e| format!("PNG 프레임 디코딩 실패: {e}"))?;
    let raw = &buf[..info.buffer_size()];
    let pixel_count = (info.width as usize)
        .checked_mul(info.height as usize)
        .ok_or_else(|| "PNG 해상도 오버플로".to_string())?;
    let mut rgba = Vec::with_capacity(pixel_count * 4);

    match info.color_type {
        png::ColorType::Rgba => {
            rgba.extend_from_slice(raw);
        }
        png::ColorType::Rgb => {
            for c in raw.chunks_exact(3) {
                rgba.extend_from_slice(&[c[0], c[1], c[2], 255]);
            }
        }
        png::ColorType::Grayscale => {
            for &g in raw {
                rgba.extend_from_slice(&[g, g, g, 255]);
            }
        }
        png::ColorType::GrayscaleAlpha => {
            for c in raw.chunks_exact(2) {
                rgba.extend_from_slice(&[c[0], c[0], c[0], c[1]]);
            }
        }
        png::ColorType::Indexed => {
            // EXPAND should already turn Indexed into RGB/RGBA, fallback safely.
            for &v in raw {
                rgba.extend_from_slice(&[v, v, v, 255]);
            }
        }
    }

    if rgba.len() != pixel_count * 4 {
        return Err(format!(
            "PNG RGBA 크기 불일치: expected {}, got {}",
            pixel_count * 4,
            rgba.len()
        ));
    }

    Ok((info.width, info.height, rgba))
}

/// Compute `mm_per_px` scale from two pixel points and their real-world distance in millimetres.
pub fn calibrate_scale_two_points(
    px_a: [f32; 2],
    px_b: [f32; 2],
    real_mm: f32,
) -> Result<f32, String> {
    if !real_mm.is_finite() || real_mm <= 0.0 {
        return Err("실제 치수(mm)는 0보다 큰 유한한 값이어야 합니다.".to_string());
    }
    let dx = px_b[0] - px_a[0];
    let dy = px_b[1] - px_a[1];
    let px_dist = (dx * dx + dy * dy).sqrt();
    if !px_dist.is_finite() || px_dist < 1e-3 {
        return Err("두 보정 점이 너무 가깝습니다.".to_string());
    }
    Ok(real_mm / px_dist)
}

/// Convert RGBA8 pixels to normalized grayscale luminance in `0.0..=1.0`.
fn rgba_to_gray(rgba: &[u8], w: usize, h: usize) -> Vec<f32> {
    let mut out = Vec::with_capacity(w * h);
    for px in rgba.chunks_exact(4).take(w * h) {
        let luma = (0.299 * px[0] as f32 + 0.587 * px[1] as f32 + 0.114 * px[2] as f32) / 255.0;
        // Blend transparent pixels onto white background.
        let a = px[3] as f32 / 255.0;
        out.push(luma * a + (1.0 - a));
    }
    out
}

fn downsample_gray(gray: &[f32], w: usize, h: usize, factor: usize) -> (Vec<f32>, usize, usize) {
    if factor <= 1 {
        return (gray.to_vec(), w, h);
    }
    let nw = (w / factor).max(1);
    let nh = (h / factor).max(1);
    let mut out = vec![0.0f32; nw * nh];
    for y in 0..nh {
        for x in 0..nw {
            let mut sum = 0.0f32;
            let mut cnt = 0.0f32;
            for dy in 0..factor {
                let sy = y * factor + dy;
                if sy >= h {
                    continue;
                }
                for dx in 0..factor {
                    let sx = x * factor + dx;
                    if sx >= w {
                        continue;
                    }
                    sum += gray[sy * w + sx];
                    cnt += 1.0;
                }
            }
            out[y * nw + x] = if cnt > 0.0 { sum / cnt } else { 1.0 };
        }
    }
    (out, nw, nh)
}

// ---------------------------------------------------------------------------
// 2. Symbol template matching (NCC + NMS) & auto placement
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SymbolPlacementKind {
    AirTerminal,
    Equipment,
    Light,
    Sprinkler,
}

impl SymbolPlacementKind {
    pub const ALL: [SymbolPlacementKind; 4] = [
        SymbolPlacementKind::AirTerminal,
        SymbolPlacementKind::Equipment,
        SymbolPlacementKind::Light,
        SymbolPlacementKind::Sprinkler,
    ];

    pub fn label(self) -> &'static str {
        match self {
            SymbolPlacementKind::AirTerminal => "공기 터미널(디퓨저)",
            SymbolPlacementKind::Equipment => "기계 장비(팬/FCU)",
            SymbolPlacementKind::Light => "조명기구",
            SymbolPlacementKind::Sprinkler => "스프링클러",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct SymbolMatch {
    /// Center pixel X in the original full-resolution image.
    pub cx: f32,
    /// Center pixel Y in the original full-resolution image.
    pub cy: f32,
    /// Matched bounding box width (px).
    pub w: f32,
    /// Matched bounding box height (px).
    pub h: f32,
    /// Normalized cross-correlation score (`-1.0..=1.0`).
    pub score: f32,
}

/// Scan an RGBA8 drawing using Normalized Cross-Correlation (NCC) and Non-Maximum Suppression (NMS)
/// to locate repeated instances of the template region `tmpl_rect = [x0, y0, tw, th]`.
pub fn match_symbol_template(
    rgba: &[u8],
    width: u32,
    height: u32,
    tmpl_rect: [u32; 4],
    min_score: f32,
    nms_radius_px: f32,
    downsample: u32,
) -> Vec<SymbolMatch> {
    let w = width as usize;
    let h = height as usize;
    if w == 0 || h == 0 || rgba.len() < w * h * 4 {
        return Vec::new();
    }
    let [tx0, ty0, tw0, th0] = tmpl_rect;
    if tw0 == 0 || th0 == 0 || tx0 + tw0 > width || ty0 + th0 > height {
        return Vec::new();
    }

    let factor = downsample.max(1) as usize;
    let full_gray = rgba_to_gray(rgba, w, h);
    let (gray, gw, gh) = downsample_gray(&full_gray, w, h, factor);

    let tx = (tx0 as usize) / factor;
    let ty = (ty0 as usize) / factor;
    let tw = ((tw0 as usize) / factor).max(1);
    let th = ((th0 as usize) / factor).max(1);
    if tx + tw > gw || ty + th > gh {
        return Vec::new();
    }

    let t_count = (tw * th) as f32;
    let mut tmpl = Vec::with_capacity(tw * th);
    let mut t_sum = 0.0f32;
    for dy in 0..th {
        for dx in 0..tw {
            let v = gray[(ty + dy) * gw + (tx + dx)];
            tmpl.push(v);
            t_sum += v;
        }
    }
    let t_mean = t_sum / t_count;
    let mut t_zero = Vec::with_capacity(tw * th);
    let mut t_norm_sq = 0.0f32;
    for &v in &tmpl {
        let d = v - t_mean;
        t_zero.push(d);
        t_norm_sq += d * d;
    }
    if t_norm_sq < 1e-6 {
        return Vec::new();
    }
    let t_norm = t_norm_sq.sqrt();

    let mut candidates: Vec<SymbolMatch> = Vec::new();
    let max_y = gh.saturating_sub(th);
    let max_x = gw.saturating_sub(tw);
    for y in 0..=max_y {
        for x in 0..=max_x {
            let mut p_sum = 0.0f32;
            for dy in 0..th {
                let row = (y + dy) * gw + x;
                for dx in 0..tw {
                    p_sum += gray[row + dx];
                }
            }
            let p_mean = p_sum / t_count;

            let mut num = 0.0f32;
            let mut p_norm_sq = 0.0f32;
            let mut idx = 0usize;
            for dy in 0..th {
                let row = (y + dy) * gw + x;
                for dx in 0..tw {
                    let pv = gray[row + dx] - p_mean;
                    num += pv * t_zero[idx];
                    p_norm_sq += pv * pv;
                    idx += 1;
                }
            }
            if p_norm_sq < 1e-6 {
                continue;
            }
            let score = num / (t_norm * p_norm_sq.sqrt());
            if score >= min_score {
                let cx = (x as f32 + tw as f32 * 0.5) * factor as f32;
                let cy = (y as f32 + th as f32 * 0.5) * factor as f32;
                candidates.push(SymbolMatch {
                    cx,
                    cy,
                    w: tw0 as f32,
                    h: th0 as f32,
                    score,
                });
            }
        }
    }

    // Sort highest score first and apply Non-Maximum Suppression (NMS).
    candidates.sort_by(|a, b| {
        b.score
            .partial_cmp(&a.score)
            .unwrap_or(std::cmp::Ordering::Equal)
    });

    let r2 = nms_radius_px.max(1.0) * nms_radius_px.max(1.0);
    let mut kept: Vec<SymbolMatch> = Vec::new();
    for c in candidates {
        let suppressed = kept.iter().any(|k| {
            let dx = c.cx - k.cx;
            let dy = c.cy - k.cy;
            dx * dx + dy * dy < r2
        });
        if !suppressed {
            kept.push(c);
        }
    }
    kept
}

/// Convert matched symbol pixel centers into model elements on `level` and append them to `proj`.
/// Returns the IDs of all newly created elements.
pub fn place_matched_symbols(
    proj: &mut Project,
    level: usize,
    sheet: &RasterSheet,
    matches: &[SymbolMatch],
    kind: SymbolPlacementKind,
) -> Vec<u64> {
    let mut created = Vec::with_capacity(matches.len());
    for (idx, m) in matches.iter().enumerate() {
        let p = sheet.px_to_model([m.cx, m.cy]);
        let id = proj.new_id();
        let el_kind = match kind {
            SymbolPlacementKind::AirTerminal => Kind::Terminal {
                p,
                size: 600.0,
                flow: 450.0,
                z: 2700.0,
                sys: DuctSys::Supply,
            },
            SymbolPlacementKind::Equipment => Kind::Equip {
                p,
                w: 900.0,
                d: 900.0,
                h: 900.0,
                rot: 0.0,
                et: EquipType::Fan,
                name: format!("EF-{}", idx + 1),
            },
            SymbolPlacementKind::Light => Kind::Light {
                p,
                w: 1200.0,
                d: 300.0,
                z: 2700.0,
                rot: 0.0,
            },
            SymbolPlacementKind::Sprinkler => Kind::Sprinkler { p, z: 2700.0 },
        };
        proj.elements.push(Element {
            id,
            level,
            kind: el_kind,
            mark: format!("SYM-{}", idx + 1),
            note: format!("SYMCOUNT score={:.2}", m.score),
        });
        created.push(id);
    }
    created
}

// ---------------------------------------------------------------------------
// 3. Revision diff (VE) & cost / sheet-metal delta analysis
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum DiffKind {
    Added,
    Removed,
    Modified,
    Unchanged,
}

impl DiffKind {
    pub fn label(self) -> &'static str {
        match self {
            DiffKind::Added => "추가",
            DiffKind::Removed => "삭제",
            DiffKind::Modified => "변경",
            DiffKind::Unchanged => "동일",
        }
    }

    pub fn color(self) -> Color32 {
        match self {
            DiffKind::Added => Color32::from_rgb(0x1E, 0x9E, 0x4A),
            DiffKind::Removed => Color32::from_rgb(0xD6, 0x28, 0x28),
            DiffKind::Modified => Color32::from_rgb(0xE0, 0x82, 0x00),
            DiffKind::Unchanged => Color32::from_rgb(0x88, 0x88, 0x88),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ElementDiff {
    pub id: u64,
    pub cat: Cat,
    pub kind: DiffKind,
    pub level: usize,
    pub old_desc: String,
    pub new_desc: String,
    pub detail: String,
    /// Representative geometry for 2D plan overlay (line endpoints or point).
    pub ends: Option<(P2, P2)>,
    pub point: Option<P2>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct CategoryDelta {
    pub cat_name: String,
    pub old_count: usize,
    pub new_count: usize,
    pub old_len_m: f32,
    pub new_len_m: f32,
    pub old_amount: f64,
    pub new_amount: f64,
}

impl CategoryDelta {
    pub fn count_delta(&self) -> isize {
        self.new_count as isize - self.old_count as isize
    }
    pub fn len_delta_m(&self) -> f32 {
        self.new_len_m - self.old_len_m
    }
    pub fn amount_delta(&self) -> f64 {
        self.new_amount - self.old_amount
    }
    pub fn amount_pct(&self) -> f64 {
        if self.old_amount.abs() < 1e-6 {
            if self.new_amount.abs() < 1e-6 {
                0.0
            } else {
                100.0
            }
        } else {
            (self.new_amount - self.old_amount) / self.old_amount * 100.0
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct RevisionDiffReport {
    #[serde(default)]
    pub basis:Vec<String>,
    pub old_name: String,
    pub new_name: String,
    pub added: usize,
    pub removed: usize,
    pub modified: usize,
    pub unchanged: usize,
    pub old_sheet_metal_kg: f32,
    pub new_sheet_metal_kg: f32,
    pub old_total_amount: f64,
    pub new_total_amount: f64,
    pub diffs: Vec<ElementDiff>,
    pub categories: Vec<CategoryDelta>,
}

impl RevisionDiffReport {
    pub fn sheet_metal_delta_kg(&self) -> f32 {
        self.new_sheet_metal_kg - self.old_sheet_metal_kg
    }
    pub fn total_amount_delta(&self) -> f64 {
        self.new_total_amount - self.old_total_amount
    }
}

fn approx_eq(a: f32, b: f32) -> bool {
    (a - b).abs() <= 1.0
}

fn p2_eq(a: P2, b: P2) -> bool {
    approx_eq(a.x, b.x) && approx_eq(a.y, b.y)
}

fn element_sig(e: &Element) -> String {
    match &e.kind {
        Kind::Wall { a, b, t, h, wt } => {
            format!("Wall:{wt:?}:{:.0},{:.0}-{:.0},{:.0}:{t:.0}:{h:.0}", a.x, a.y, b.x, b.y)
        }
        Kind::Duct { a, b, w, h, z, sys } => {
            format!("Duct:{sys:?}:{:.0},{:.0}-{:.0},{:.0}:{w:.0}x{h:.0}@{z:.0}", a.x, a.y, b.x, b.y)
        }
        Kind::Pipe { a, b, dia, z, sys } => {
            format!("Pipe:{sys:?}:{:.0},{:.0}-{:.0},{:.0}:D{dia:.0}@{z:.0}", a.x, a.y, b.x, b.y)
        }
        Kind::Tray { a, b, w, h, z, sys } => {
            // 4C W2: a power tray keeps its old signature
            let s = if sys.is_power() { String::new() } else { format!(":{sys:?}") };
            format!("Tray{s}:{:.0},{:.0}-{:.0},{:.0}:{w:.0}x{h:.0}@{z:.0}", a.x, a.y, b.x, b.y)
        }
        Kind::Terminal { p, size, flow, z, sys } => {
            format!("Terminal:{sys:?}:{:.0},{:.0}:{size:.0}:{flow:.0}@{z:.0}", p.x, p.y)
        }
        Kind::Equip { p, w, d, h, et, .. } => {
            format!("Equip:{et:?}:{:.0},{:.0}:{w:.0}x{d:.0}x{h:.0}", p.x, p.y)
        }
        Kind::Sprinkler { p, z } => format!("Sprinkler:{:.0},{:.0}@{z:.0}", p.x, p.y),
        Kind::Light { p, w, d, z, .. } => format!("Light:{:.0},{:.0}:{w:.0}x{d:.0}@{z:.0}", p.x, p.y),
        Kind::Panel { p, w, d, h, .. } => format!("Panel:{:.0},{:.0}:{w:.0}x{d:.0}x{h:.0}", p.x, p.y),
        _ => format!("{:?}:{:.0}:{:.0}", e.cat(), e.length(), e.width()),
    }
}

fn elements_equal(a: &Element, b: &Element) -> Option<String> {
    if a.level != b.level {
        return Some(format!("층 {} -> {}", a.level + 1, b.level + 1));
    }
    if a.cat() != b.cat() {
        return Some(format!("카테고리 {} -> {}", a.cat().name(), b.cat().name()));
    }
    match (&a.kind, &b.kind) {
        (
            Kind::Wall { a: a1, b: b1, t: t1, h: h1, wt: wt1 },
            Kind::Wall { a: a2, b: b2, t: t2, h: h2, wt: wt2 },
        ) => {
            if p2_eq(*a1, *a2) && p2_eq(*b1, *b2) && approx_eq(*t1, *t2) && approx_eq(*h1, *h2) && wt1 == wt2 {
                None
            } else {
                Some(format!(
                    "벽 길이 {:.2}m -> {:.2}m, 두께 {:.0} -> {:.0}mm",
                    a1.dist(*b1) / 1000.0,
                    a2.dist(*b2) / 1000.0,
                    t1,
                    t2
                ))
            }
        }
        (
            Kind::Duct { a: a1, b: b1, w: w1, h: h1, z: z1, sys: s1 },
            Kind::Duct { a: a2, b: b2, w: w2, h: h2, z: z2, sys: s2 },
        ) => {
            if p2_eq(*a1, *a2) && p2_eq(*b1, *b2) && approx_eq(*w1, *w2) && approx_eq(*h1, *h2) && approx_eq(*z1, *z2) && s1 == s2 {
                None
            } else {
                Some(format!(
                    "덕트 {:.0}x{:.0} -> {:.0}x{:.0}, L {:.2}m -> {:.2}m",
                    w1, h1, w2, h2, a1.dist(*b1) / 1000.0, a2.dist(*b2) / 1000.0
                ))
            }
        }
        (
            Kind::Pipe { a: a1, b: b1, dia: d1, z: z1, sys: s1 },
            Kind::Pipe { a: a2, b: b2, dia: d2, z: z2, sys: s2 },
        ) => {
            if p2_eq(*a1, *a2) && p2_eq(*b1, *b2) && approx_eq(*d1, *d2) && approx_eq(*z1, *z2) && s1 == s2 {
                None
            } else {
                Some(format!(
                    "배관 D{:.0} -> D{:.0}, L {:.2}m -> {:.2}m",
                    d1, d2, a1.dist(*b1) / 1000.0, a2.dist(*b2) / 1000.0
                ))
            }
        }
        (
            Kind::Tray { a: a1, b: b1, w: w1, h: h1, z: z1, sys: s1 },
            Kind::Tray { a: a2, b: b2, w: w2, h: h2, z: z2, sys: s2 },
        ) => {
            if p2_eq(*a1, *a2) && p2_eq(*b1, *b2) && approx_eq(*w1, *w2) && approx_eq(*h1, *h2) && approx_eq(*z1, *z2) && s1 == s2 {
                None
            } else if s1 != s2 {
                Some(format!("트레이 {} -> {}, {:.0}x{:.0} -> {:.0}x{:.0}", s1.name(), s2.name(), w1, h1, w2, h2))
            } else {
                Some(format!("트레이 {:.0}x{:.0} -> {:.0}x{:.0}", w1, h1, w2, h2))
            }
        }
        (
            Kind::Terminal { p: p1, size: s1, flow: f1, z: z1, sys: sys1 },
            Kind::Terminal { p: p2_, size: s2, flow: f2, z: z2, sys: sys2 },
        ) => {
            if p2_eq(*p1, *p2_) && approx_eq(*s1, *s2) && approx_eq(*f1, *f2) && approx_eq(*z1, *z2) && sys1 == sys2 {
                None
            } else {
                Some(format!("터미널 {:.0} -> {:.0}, 풍량 {:.0} -> {:.0}", s1, s2, f1, f2))
            }
        }
        (
            Kind::Equip { p: p1, w: w1, d: d1, h: h1, et: et1, .. },
            Kind::Equip { p: p2_, w: w2, d: d2, h: h2, et: et2, .. },
        ) => {
            if p2_eq(*p1, *p2_) && approx_eq(*w1, *w2) && approx_eq(*d1, *d2) && approx_eq(*h1, *h2) && et1 == et2 {
                None
            } else {
                Some(format!("장비 {:.0}x{:.0}x{:.0} -> {:.0}x{:.0}x{:.0}", w1, d1, h1, w2, d2, h2))
            }
        }
        _ => {
            if element_sig(a) == element_sig(b) {
                None
            } else {
                Some("속성 또는 위치 변경".to_string())
            }
        }
    }
}

fn approx_element_amount(proj: &Project, e: &Element) -> f64 {
    let Some(key) = schedule::price_key(e) else {
        return 0.0;
    };
    let unit = proj
        .prices
        .get(&key)
        .copied()
        .or_else(|| schedule::example_price(&key))
        .unwrap_or(0.0);
    let qty = match &e.kind {
        Kind::Duct { a, b, w, h, .. } => {
            (2.0 * (w + h) / 1000.0 * a.dist(*b) / 1000.0) as f64
        }
        Kind::Wall { a, b, h, .. } => (a.dist(*b) * h / 1.0e6) as f64,
        Kind::Pipe { a, b, .. } => (a.dist(*b) / 1000.0) as f64,
        Kind::Tray { a, b, .. } => (a.dist(*b) / 1000.0) as f64,
        _ => 1.0,
    };
    unit * qty
}

/// Compare two `Project` revisions and produce an element-level diff plus category/cost/sheet-metal deltas.
pub fn compare_projects(old_proj: &Project, new_proj: &Project) -> RevisionDiffReport {
    let old_by_id: HashMap<u64, &Element> = old_proj.elements.iter().map(|e| (e.id, e)).collect();
    let new_by_id: HashMap<u64, &Element> = new_proj.elements.iter().map(|e| (e.id, e)).collect();

    let mut matched_old: HashSet<u64> = HashSet::new();
    let mut matched_new: HashSet<u64> = HashSet::new();
    let mut diffs: Vec<ElementDiff> = Vec::new();

    // Pass 1: exact ID matching.
    for (id, ne) in &new_by_id {
        if let Some(oe) = old_by_id.get(id) {
            matched_old.insert(*id);
            matched_new.insert(*id);
            if let Some(detail) = elements_equal(oe, ne) {
                diffs.push(ElementDiff {
                    id: *id,
                    cat: ne.cat(),
                    kind: DiffKind::Modified,
                    level: ne.level,
                    old_desc: oe.describe(),
                    new_desc: ne.describe(),
                    detail,
                    ends: ne.ends(),
                    point: ne.point(),
                });
            } else {
                diffs.push(ElementDiff {
                    id: *id,
                    cat: ne.cat(),
                    kind: DiffKind::Unchanged,
                    level: ne.level,
                    old_desc: oe.describe(),
                    new_desc: ne.describe(),
                    detail: String::new(),
                    ends: ne.ends(),
                    point: ne.point(),
                });
            }
        }
    }

    // Pass 2: signature matching for unmatched elements (handles re-imported IDs).
    let mut old_sig_map: HashMap<String, Vec<u64>> = HashMap::new();
    for oe in &old_proj.elements {
        if !matched_old.contains(&oe.id) {
            old_sig_map.entry(element_sig(oe)).or_default().push(oe.id);
        }
    }
    for ne in &new_proj.elements {
        if matched_new.contains(&ne.id) {
            continue;
        }
        let sig = element_sig(ne);
        if let Some(list) = old_sig_map.get_mut(&sig) {
            if let Some(old_id) = list.pop() {
                matched_old.insert(old_id);
                matched_new.insert(ne.id);
                let oe = old_by_id[&old_id];
                diffs.push(ElementDiff {
                    id: ne.id,
                    cat: ne.cat(),
                    kind: DiffKind::Unchanged,
                    level: ne.level,
                    old_desc: oe.describe(),
                    new_desc: ne.describe(),
                    detail: "시그니처 일치".to_string(),
                    ends: ne.ends(),
                    point: ne.point(),
                });
            }
        }
    }

    // Remaining unmatched new elements -> Added.
    for ne in &new_proj.elements {
        if !matched_new.contains(&ne.id) {
            diffs.push(ElementDiff {
                id: ne.id,
                cat: ne.cat(),
                kind: DiffKind::Added,
                level: ne.level,
                old_desc: String::new(),
                new_desc: ne.describe(),
                detail: "신규 추가".to_string(),
                ends: ne.ends(),
                point: ne.point(),
            });
        }
    }

    // Remaining unmatched old elements -> Removed.
    for oe in &old_proj.elements {
        if !matched_old.contains(&oe.id) {
            diffs.push(ElementDiff {
                id: oe.id,
                cat: oe.cat(),
                kind: DiffKind::Removed,
                level: oe.level,
                old_desc: oe.describe(),
                new_desc: String::new(),
                detail: "삭제됨".to_string(),
                ends: oe.ends(),
                point: oe.point(),
            });
        }
    }

    diffs.sort_by_key(|d| (d.kind, d.cat, d.id));

    let mut added = 0usize;
    let mut removed = 0usize;
    let mut modified = 0usize;
    let mut unchanged = 0usize;
    for d in &diffs {
        match d.kind {
            DiffKind::Added => added += 1,
            DiffKind::Removed => removed += 1,
            DiffKind::Modified => modified += 1,
            DiffKind::Unchanged => unchanged += 1,
        }
    }

    // Category aggregation.
    let mut cat_map: BTreeMap<Cat, CategoryDelta> = BTreeMap::new();
    let mut old_total_amount = 0.0f64;
    let mut new_total_amount = 0.0f64;

    for e in &old_proj.elements {
        let amt = approx_element_amount(old_proj, e);
        old_total_amount += amt;
        let entry = cat_map.entry(e.cat()).or_insert_with(|| CategoryDelta {
            cat_name: e.cat().name().to_string(),
            ..Default::default()
        });
        entry.old_count += 1;
        entry.old_len_m += e.length() / 1000.0;
        entry.old_amount += amt;
    }
    for e in &new_proj.elements {
        let amt = approx_element_amount(new_proj, e);
        new_total_amount += amt;
        let entry = cat_map.entry(e.cat()).or_insert_with(|| CategoryDelta {
            cat_name: e.cat().name().to_string(),
            ..Default::default()
        });
        entry.new_count += 1;
        entry.new_len_m += e.length() / 1000.0;
        entry.new_amount += amt;
    }

    let old_sm = autoroute::sheet_metal_summary(old_proj);
    let new_sm = autoroute::sheet_metal_summary(new_proj);

    let examples=|p:&Project|p.elements.iter().filter_map(schedule::price_key).filter(|key|p.example_prices.contains(key)||(!p.prices.contains_key(key)&&schedule::example_price(key).is_some())).count();
    RevisionDiffReport {
        basis: vec![format!("예시 단가 사용 요소 행 변경 전 {}개, 변경 후 {}개",examples(old_proj),examples(new_proj))],
        old_name: old_proj.name.clone(),
        new_name: new_proj.name.clone(),
        added,
        removed,
        modified,
        unchanged,
        old_sheet_metal_kg: old_sm.total_weight_kg,
        new_sheet_metal_kg: new_sm.total_weight_kg,
        old_total_amount,
        new_total_amount,
        diffs,
        categories: cat_map.into_values().collect(),
    }
}

/// Per-trade VE cost delta derived from Korean estimating (`kestimate`).
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct TradeVeDelta {
    pub trade: String,
    pub old_krw: i64,
    pub new_krw: i64,
    pub delta_krw: i64,
    pub delta_pct: f64,
}

/// VE revision comparison report with element IDs for 3D viewport highlighting and KRW cost deltas.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct RevisionVeReport {
    #[serde(default)]
    pub basis: Vec<String>,
    pub added_count: usize,
    pub removed_count: usize,
    pub modified_count: usize,
    pub added_ids: Vec<u64>,
    pub removed_ids: Vec<u64>,
    pub modified_ids: Vec<u64>,
    pub highlight_3d_ids: Vec<u64>,
    pub old_total_krw: i64,
    pub new_total_krw: i64,
    pub delta_krw: i64,
    pub delta_pct: f64,
    pub trade_deltas: Vec<TradeVeDelta>,
}

/// Compare two `Project` revisions using `compare_projects` and `kestimate::compute_korean_estimate`.
pub fn compare_projects_ve(old_proj: &Project, new_proj: &Project) -> RevisionVeReport {
    let diff = compare_projects(old_proj, new_proj);
    let mut added_ids = Vec::new();
    let mut removed_ids = Vec::new();
    let mut modified_ids = Vec::new();
    for d in &diff.diffs {
        match d.kind {
            DiffKind::Added => added_ids.push(d.id),
            DiffKind::Removed => removed_ids.push(d.id),
            DiffKind::Modified => modified_ids.push(d.id),
            DiffKind::Unchanged => {}
        }
    }
    let mut highlight_3d_ids = Vec::with_capacity(added_ids.len() + modified_ids.len());
    highlight_3d_ids.extend_from_slice(&added_ids);
    highlight_3d_ids.extend_from_slice(&modified_ids);
    highlight_3d_ids.sort_unstable();
    highlight_3d_ids.dedup();

    let cfg = crate::kestimate::EstimateConfig::default();
    let old_est = crate::kestimate::compute_korean_estimate(old_proj, &cfg);
    let new_est = crate::kestimate::compute_korean_estimate(new_proj, &cfg);

    let old_total_krw = old_est.summary.grand_total.round() as i64;
    let new_total_krw = new_est.summary.grand_total.round() as i64;
    let delta_krw = new_total_krw - old_total_krw;
    let delta_pct = if old_total_krw == 0 {
        if new_total_krw == 0 {
            0.0
        } else {
            100.0
        }
    } else {
        (delta_krw as f64 / old_total_krw as f64) * 100.0
    };

    let mut trades: BTreeMap<String, (i64, i64)> = BTreeMap::new();
    for line in &old_est.lines {
        let entry = trades.entry(line.category.clone()).or_insert((0, 0));
        entry.0 += line.total_amt.round() as i64;
    }
    for line in &new_est.lines {
        let entry = trades.entry(line.category.clone()).or_insert((0, 0));
        entry.1 += line.total_amt.round() as i64;
    }
    let trade_deltas = trades
        .into_iter()
        .map(|(trade, (old_krw, new_krw))| {
            let d_krw = new_krw - old_krw;
            let d_pct = if old_krw == 0 {
                if new_krw == 0 {
                    0.0
                } else {
                    100.0
                }
            } else {
                (d_krw as f64 / old_krw as f64) * 100.0
            };
            TradeVeDelta {
                trade,
                old_krw,
                new_krw,
                delta_krw: d_krw,
                delta_pct: d_pct,
            }
        })
        .collect();

    let mut basis = diff.basis;
    basis.push(format!("위 수량표 단가와 별도로 VE 공사비는 견적의 내장 예시 단가를 적용 (변경 전 {}행, 변경 후 {}행). 모델 단가표를 반영하지 않음.", old_est.lines.len(),new_est.lines.len()));
    basis.extend(new_est.basis);
    RevisionVeReport {
        basis,
        added_count: added_ids.len(),
        removed_count: removed_ids.len(),
        modified_count: modified_ids.len(),
        added_ids,
        removed_ids,
        modified_ids,
        highlight_3d_ids,
        old_total_krw,
        new_total_krw,
        delta_krw,
        delta_pct,
        trade_deltas,
    }
}

/// Format a `RevisionVeReport` as a NanumGothic-safe Markdown table.
pub fn format_revision_ve_markdown(report: &RevisionVeReport) -> String {
    let mut out = String::new();
    out.push_str("# 리비전 VE 공사비 증감 보고서\n\n");
    for line in &report.basis { out.push_str(&format!("- {line}\n")); }
    out.push('\n');
    out.push_str(&format!(
        "- 추가: {}개 / 삭제: {}개 / 변경: {}개 (3D 강조 대상: {}개)\n",
        report.added_count,
        report.removed_count,
        report.modified_count,
        report.highlight_3d_ids.len()
    ));
    out.push_str(&format!(
        "- 총공사비(VAT 포함): {}원 -> {}원 (증감: {:+}원, {:+.1}%)\n\n",
        report.old_total_krw, report.new_total_krw, report.delta_krw, report.delta_pct
    ));
    out.push_str("| 공종 | 변경전(원) | 변경후(원) | 증감(원) | 증감률(%) |\n");
    out.push_str("| --- | ---: | ---: | ---: | ---: |\n");
    for td in &report.trade_deltas {
        out.push_str(&format!(
            "| {} | {} | {} | {:+} | {:+.1}% |\n",
            td.trade, td.old_krw, td.new_krw, td.delta_krw, td.delta_pct
        ));
    }
    out
}

/// Export a VE revision diff report as a UTF-8 (with BOM) CSV document.
pub fn export_revision_diff_csv(rep: &RevisionDiffReport) -> String {
    let esc = |s: &str| {
        if s.contains(',') || s.contains('"') || s.contains('\n') {
            format!("\"{}\"", s.replace('"', "\"\""))
        } else {
            s.to_string()
        }
    };
    let mut out = String::from("\u{FEFF}");
    out.push_str(&format!(
        "구분,항목,변경전({}),변경후({}),증감,증감률(%)\n",
        esc(&rep.old_name),
        esc(&rep.new_name)
    ));
    out.push_str(&format!("계산 근거,{},,,,\n",esc(&rep.basis.join(" / "))));
    out.push_str(&format!(
        "요약,덕트 판금 중량(kg),{:.2},{:.2},{:+.2},\n",
        rep.old_sheet_metal_kg,
        rep.new_sheet_metal_kg,
        rep.sheet_metal_delta_kg()
    ));
    out.push_str(&format!(
        "요약,개략 공사비 합계(원),{:.0},{:.0},{:+.0},\n",
        rep.old_total_amount,
        rep.new_total_amount,
        rep.total_amount_delta()
    ));
    for c in &rep.categories {
        out.push_str(&format!(
            "카테고리,{},{}EA / {:.2}m / {:.0}원,{}EA / {:.2}m / {:.0}원,{:+}EA / {:+.2}m / {:+.0}원,{:+.1}%\n",
            esc(&c.cat_name),
            c.old_count,
            c.old_len_m,
            c.old_amount,
            c.new_count,
            c.new_len_m,
            c.new_amount,
            c.count_delta(),
            c.len_delta_m(),
            c.amount_delta(),
            c.amount_pct()
        ));
    }
    out.push('\n');
    out.push_str("상태,ID,카테고리,층,변경전 설명,변경후 설명,상세\n");
    for d in &rep.diffs {
        if d.kind == DiffKind::Unchanged {
            continue;
        }
        out.push_str(&format!(
            "{},{},{},{},{},{},{}\n",
            d.kind.label(),
            d.id,
            esc(d.cat.name()),
            d.level + 1,
            esc(&d.old_desc),
            esc(&d.new_desc),
            esc(&d.detail)
        ));
    }
    out
}

// ---------------------------------------------------------------------------
// 4. 2D Plan overlay helper & UI state
// ---------------------------------------------------------------------------

/// Draw revision diff highlights on a 2D plan painter.
/// Added = green, Modified = orange, Removed = dashed red.
pub fn paint_diff_overlay(
    painter: &egui::Painter,
    rep: &RevisionDiffReport,
    to_screen: impl Fn(P2) -> Pos2,
    show_removed: bool,
) {
    for d in &rep.diffs {
        if d.kind == DiffKind::Unchanged {
            continue;
        }
        if d.kind == DiffKind::Removed && !show_removed {
            continue;
        }
        let col = d.kind.color();
        if let Some((a, b)) = d.ends {
            let pa = to_screen(a);
            let pb = to_screen(b);
            if d.kind == DiffKind::Removed {
                draw_dashed_line(painter, pa, pb, Stroke::new(2.2, col), 8.0, 5.0);
            } else {
                painter.line_segment([pa, pb], Stroke::new(3.0, col));
            }
        } else if let Some(p) = d.point {
            let pc = to_screen(p);
            painter.circle_stroke(pc, 9.0, Stroke::new(2.2, col));
        }
    }
}

fn draw_dashed_line(
    painter: &egui::Painter,
    a: Pos2,
    b: Pos2,
    stroke: Stroke,
    dash: f32,
    gap: f32,
) {
    let dx = b.x - a.x;
    let dy = b.y - a.y;
    let len = (dx * dx + dy * dy).sqrt();
    if len < 1e-3 {
        return;
    }
    let ux = dx / len;
    let uy = dy / len;
    let mut t = 0.0f32;
    while t < len {
        let t_end = (t + dash).min(len);
        let p0 = Pos2::new(a.x + ux * t, a.y + uy * t);
        let p1 = Pos2::new(a.x + ux * t_end, a.y + uy * t_end);
        painter.line_segment([p0, p1], stroke);
        t += dash + gap;
    }
}

/// UI state for the Raster Symbol Count & Revision Diff (VE) window.
#[derive(Clone, Debug)]
pub struct RevDiffUi {
    pub open: bool,
    pub show_overlay: bool,
    pub show_removed: bool,
    pub min_score: f32,
    pub placement_kind: SymbolPlacementKind,
    pub real_mm_input: f32,
    pub sheet: Option<RasterSheet>,
    pub matches: Vec<SymbolMatch>,
    pub report: Option<RevisionDiffReport>,
    pub status: String,
}

impl Default for RevDiffUi {
    fn default() -> Self {
        Self {
            open: false,
            show_overlay: true,
            show_removed: true,
            min_score: 0.78,
            placement_kind: SymbolPlacementKind::AirTerminal,
            real_mm_input: 6000.0,
            sheet: None,
            matches: Vec::new(),
            report: None,
            status: String::new(),
        }
    }
}

// ---------------------------------------------------------------------------
// 5. Unit tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn encode_rgba_png(w: u32, h: u32, rgba: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut out, w, h);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            let mut writer = enc.write_header().expect("png header");
            writer.write_image_data(rgba).expect("png data");
        }
        out
    }

    fn draw_diffuser_symbol(rgba: &mut [u8], img_w: u32, cx: i32, cy: i32, r: i32) {
        let set_black = |buf: &mut [u8], x: i32, y: i32| {
            if x >= 0 && y >= 0 && x < img_w as i32 {
                let idx = ((y as u32 * img_w + x as u32) * 4) as usize;
                if idx + 3 < buf.len() {
                    buf[idx] = 0;
                    buf[idx + 1] = 0;
                    buf[idx + 2] = 0;
                    buf[idx + 3] = 255;
                }
            }
        };
        // Outer square border
        for d in -r..=r {
            set_black(rgba, cx + d, cy - r);
            set_black(rgba, cx + d, cy + r);
            set_black(rgba, cx - r, cy + d);
            set_black(rgba, cx + r, cy + d);
        }
        // Inner cross
        for d in -r..=r {
            set_black(rgba, cx + d, cy);
            set_black(rgba, cx, cy + d);
        }
    }

    #[test]
    fn png_calibrate_match_and_place_four_diffusers() {
        let w = 160u32;
        let h = 160u32;
        let mut rgba = vec![255u8; (w * h * 4) as usize];
        let centers = [(30, 30), (110, 30), (30, 110), (110, 110)];
        for &(cx, cy) in &centers {
            draw_diffuser_symbol(&mut rgba, w, cx, cy, 8);
        }

        let png_bytes = encode_rgba_png(w, h, &rgba);
        let (dw, dh, drgba) = decode_png_rgba(&png_bytes).expect("decode png");
        assert_eq!((dw, dh), (w, h));
        assert_eq!(drgba.len(), (w * h * 4) as usize);

        let mm_per_px = calibrate_scale_two_points([0.0, 0.0], [100.0, 0.0], 6000.0)
            .expect("calibrate scale");
        assert!((mm_per_px - 60.0).abs() < 1e-4);

        let mut sheet = RasterSheet::new("test.png", dw, dh, drgba);
        sheet.mm_per_px = mm_per_px;

        let matches = match_symbol_template(&sheet.rgba, dw, dh, [20, 20, 21, 21], 0.85, 25.0, 1);
        assert_eq!(matches.len(), 4, "expected 4 diffuser matches, got {:?}", matches);

        let mut proj = Project::blank();
        let ids = place_matched_symbols(
            &mut proj,
            0,
            &sheet,
            &matches,
            SymbolPlacementKind::AirTerminal,
        );
        assert_eq!(ids.len(), 4);
        assert_eq!(
            proj.elements
                .iter()
                .filter(|e| e.cat() == Cat::Terminal)
                .count(),
            4
        );
    }

    #[test]
    fn revision_diff_counts_and_sheet_metal_delta() {
        let mut old_p = Project::blank();
        old_p.name = "RevA".into();
        let id_wall = old_p.new_id();
        let id_duct = old_p.new_id();
        let id_pipe = old_p.new_id();
        old_p.elements.push(Element {
            id: id_wall,
            level: 0,
            kind: Kind::Wall {
                a: p2(0.0, 0.0),
                b: p2(5000.0, 0.0),
                t: 200.0,
                h: 3000.0,
                wt: WallType::Int200,
            },
            mark: "W1".into(),
            note: String::new(),
        });
        old_p.elements.push(Element {
            id: id_duct,
            level: 0,
            kind: Kind::Duct {
                a: p2(0.0, 1000.0),
                b: p2(4000.0, 1000.0),
                w: 300.0,
                h: 250.0,
                z: 2800.0,
                sys: DuctSys::Supply,
            },
            mark: "D1".into(),
            note: String::new(),
        });
        old_p.elements.push(Element {
            id: id_pipe,
            level: 0,
            kind: Kind::Pipe {
                a: p2(0.0, 2000.0),
                b: p2(3000.0, 2000.0),
                dia: 50.0,
                z: 2600.0,
                sys: PipeSys::HwSupply,
            },
            mark: "P1".into(),
            note: String::new(),
        });

        let mut new_p = old_p.clone();
        new_p.name = "RevB".into();
        // Move wall
        if let Kind::Wall { a, b, .. } = &mut new_p.elements[0].kind {
            a.y += 500.0;
            b.y += 500.0;
        }
        // Resize duct larger (increases sheet-metal weight)
        if let Kind::Duct { w, h, .. } = &mut new_p.elements[1].kind {
            *w = 600.0;
            *h = 400.0;
        }
        // Remove pipe
        new_p.elements.retain(|e| e.id != id_pipe);
        // Add terminal
        let id_term = new_p.new_id();
        new_p.elements.push(Element {
            id: id_term,
            level: 0,
            kind: Kind::Terminal {
                p: p2(2000.0, 1000.0),
                size: 600.0,
                flow: 450.0,
                z: 2700.0,
                sys: DuctSys::Supply,
            },
            mark: "T1".into(),
            note: String::new(),
        });

        let rep = compare_projects(&old_p, &new_p);
        assert_eq!(rep.added, 1);
        assert_eq!(rep.removed, 1);
        assert_eq!(rep.modified, 2);
        assert!(rep.sheet_metal_delta_kg() > 0.0);

        let csv = export_revision_diff_csv(&rep);
        assert!(csv.starts_with('\u{FEFF}'));
        assert!(csv.contains("추가"));
        assert!(csv.contains("변경"));
        assert!(csv.contains("삭제"));
    }

    #[test]
    fn revision_ve_cost_delta_and_markdown() {
        let mut old_p = Project::blank();
        old_p.name = "RevA".into();
        let id_duct = old_p.new_id();
        old_p.elements.push(Element {
            id: id_duct,
            level: 0,
            kind: Kind::Duct {
                a: p2(0.0, 1000.0),
                b: p2(4000.0, 1000.0),
                w: 300.0,
                h: 250.0,
                z: 2800.0,
                sys: DuctSys::Supply,
            },
            mark: "D1".into(),
            note: String::new(),
        });

        let mut new_p = old_p.clone();
        new_p.name = "RevB".into();
        if let Kind::Duct { w, h, .. } = &mut new_p.elements[0].kind {
            *w = 600.0;
            *h = 400.0;
        }
        let id_pipe = new_p.new_id();
        new_p.elements.push(Element {
            id: id_pipe,
            level: 0,
            kind: Kind::Pipe {
                a: p2(0.0, 2000.0),
                b: p2(3000.0, 2000.0),
                dia: 80.0,
                z: 2600.0,
                sys: PipeSys::ColdWater,
            },
            mark: "P1".into(),
            note: String::new(),
        });

        let ve = compare_projects_ve(&old_p, &new_p);
        assert_ne!(ve.delta_krw, 0);
        assert!(!ve.highlight_3d_ids.is_empty());
        assert_eq!(ve.added_count, 1);
        assert_eq!(ve.modified_count, 1);

        let md = format_revision_ve_markdown(&ve);
        assert!(md.contains("리비전 VE 공사비 증감 보고서"));
        assert!(md.contains("| 공종 |"));
    }
}
