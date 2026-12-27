//! Pure Rust multi-page vector PDF 1.4 shop drawing plotter and riser diagram exporter.
//!
//! No external C/PDF crates or `std::fs` calls are used, so this module compiles
//! cleanly on both desktop and `wasm32` targets.

use crate::model::{band, p2, rect_corners, Cat, DuctSys, Element, Kind, P2, PipeSys, Project};
use std::collections::BTreeMap;
use std::fmt::Write as _;

const MM_TO_PT: f64 = 72.0 / 25.4;

/// ISO landscape paper sizes for plotted drawing sheets.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum PaperSize {
    A3Landscape,
    A1Landscape,
}

impl PaperSize {
    /// Width and height in millimetres.
    pub fn size_mm(self) -> (f64, f64) {
        match self {
            PaperSize::A3Landscape => (420.0, 297.0),
            PaperSize::A1Landscape => (841.0, 594.0),
        }
    }

    /// Width and height in PDF points (1/72 inch).
    pub fn size_pt(self) -> (f64, f64) {
        let (w, h) = self.size_mm();
        (w * MM_TO_PT, h * MM_TO_PT)
    }

    pub fn code(self) -> &'static str {
        match self {
            PaperSize::A3Landscape => "A3",
            PaperSize::A1Landscape => "A1",
        }
    }
}

/// Configuration for multi-page vector PDF export.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct PdfPlotConfig {
    pub paper: PaperSize,
    pub scale_denom: u32,
    pub project_title: String,
    pub include_riser_diagram: bool,
    pub include_schedule_sheet: bool,
}

impl Default for PdfPlotConfig {
    fn default() -> Self {
        Self {
            paper: PaperSize::A3Landscape,
            scale_denom: 100,
            project_title: "PlanBOM MEP Shop Drawings".to_string(),
            include_riser_diagram: true,
            include_schedule_sheet: true,
        }
    }
}

/// Export the project to a multi-page vector PDF 1.4 byte vector.
pub fn export_project_pdf(proj: &Project, cfg: &PdfPlotConfig) -> Vec<u8> {
    let (pw, ph) = cfg.paper.size_pt();
    let mut doc = PdfDoc::new();
    let total_plan_sheets = proj.levels.len().max(1);
    let total_sheets = total_plan_sheets
        + usize::from(cfg.include_riser_diagram)
        + usize::from(cfg.include_schedule_sheet);

    // 1..L: Floor plan sheets
    for li in 0..total_plan_sheets {
        let level_name = proj
            .levels
            .get(li)
            .map(|l| safe_label(&l.name, &format!("LEVEL {}", li + 1)))
            .unwrap_or_else(|| format!("LEVEL {}", li + 1));
        let level_elev = proj.levels.get(li).map(|l| l.elev).unwrap_or(0.0);
        let sheet_no = li + 1;
        let mut s = PdfStream::new();
        draw_plan_sheet(
            &mut s,
            proj,
            cfg,
            li,
            &level_name,
            level_elev,
            sheet_no,
            total_sheets,
            pw,
            ph,
        );
        doc.add_page(pw, ph, s.finish());
    }

    let mut next_sheet = total_plan_sheets + 1;

    // Riser diagram sheet
    if cfg.include_riser_diagram {
        let mut s = PdfStream::new();
        draw_riser_sheet(&mut s, proj, cfg, next_sheet, total_sheets, pw, ph);
        doc.add_page(pw, ph, s.finish());
        next_sheet += 1;
    }

    // Schedule & legend sheet
    if cfg.include_schedule_sheet {
        let mut s = PdfStream::new();
        draw_schedule_sheet(&mut s, proj, cfg, next_sheet, total_sheets, pw, ph);
        doc.add_page(pw, ph, s.finish());
    }

    doc.build()
}

/// Count `/Type /Page` entries in a PDF byte slice (excluding `/Type /Pages`).
pub fn count_pdf_pages(pdf_bytes: &[u8]) -> usize {
    let text = String::from_utf8_lossy(pdf_bytes);
    let needle = "/Type /Page";
    let mut count = 0;
    let mut pos = 0;
    while let Some(rel) = text[pos..].find(needle) {
        let end = pos + rel + needle.len();
        let next = text.as_bytes().get(end).copied();
        if !matches!(next, Some(b's') | Some(b'S') | Some(b'a'..=b'z') | Some(b'A'..=b'Z')) {
            count += 1;
        }
        pos = end;
    }
    count
}

// ---------------------------------------------------------------------------
// Text safety for Base14 Helvetica / Courier
// ---------------------------------------------------------------------------

/// Convert arbitrary text into a Base14-safe ASCII string for PDF text operators.
fn pdf_ascii(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            'Ø' | '⌀' | 'ø' => out.push_str("DN"),
            '°' => out.push_str(" deg"),
            '±' => out.push_str("+/-"),
            '²' => out.push('2'),
            '³' => out.push('3'),
            '×' => out.push('x'),
            ' '..='~' => out.push(ch),
            '\t' | '\n' | '\r' => out.push(' '),
            _ => {
                if !out.ends_with('?') && !out.is_empty() {
                    out.push(' ');
                }
            }
        }
    }
    let trimmed = out.trim();
    if trimmed.is_empty() {
        String::new()
    } else {
        trimmed.to_string()
    }
}

/// Use `s` if it yields meaningful ASCII, otherwise return `fallback`.
fn safe_label(s: &str, fallback: &str) -> String {
    let a = pdf_ascii(s);
    if a.is_empty() || !a.chars().any(|c| c.is_ascii_alphanumeric()) {
        fallback.to_string()
    } else {
        a
    }
}

/// Escape a PDF literal string `(...)`.
fn pdf_escape(s: &str) -> String {
    let a = pdf_ascii(s);
    let mut out = String::with_capacity(a.len() + 4);
    for ch in a.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '(' => out.push_str("\\("),
            ')' => out.push_str("\\)"),
            c => out.push(c),
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Minimal pure-Rust PDF 1.4 writer
// ---------------------------------------------------------------------------

struct PdfPage {
    width_pt: f64,
    height_pt: f64,
    content: Vec<u8>,
}

struct PdfDoc {
    pages: Vec<PdfPage>,
}

impl PdfDoc {
    fn new() -> Self {
        Self { pages: Vec::new() }
    }

    fn add_page(&mut self, width_pt: f64, height_pt: f64, content: Vec<u8>) {
        self.pages.push(PdfPage { width_pt, height_pt, content });
    }

    fn build(self) -> Vec<u8> {
        // Object layout:
        // 1: Catalog
        // 2: Pages
        // 3: Font /F1 (Helvetica)
        // 4: Font /F2 (Courier)
        // For each page i:
        //   5 + i*2: Page dict
        //   6 + i*2: Content stream
        let mut objects: Vec<Vec<u8>> = Vec::with_capacity(4 + self.pages.len() * 2);

        let mut kids = String::new();
        for i in 0..self.pages.len() {
            let page_obj_id = 5 + i * 2;
            if i > 0 {
                kids.push(' ');
            }
            let _ = write!(kids, "{page_obj_id} 0 R");
        }

        objects.push(b"<< /Type /Catalog /Pages 2 0 R >>".to_vec());
        objects.push(
            format!(
                "<< /Type /Pages /Kids [{kids}] /Count {} >>",
                self.pages.len()
            )
            .into_bytes(),
        );
        objects.push(b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_vec());
        objects.push(b"<< /Type /Font /Subtype /Type1 /BaseFont /Courier >>".to_vec());

        for (i, page) in self.pages.iter().enumerate() {
            let content_obj_id = 6 + i * 2;
            let page_dict = format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {:.2} {:.2}] /Resources << /Font << /F1 3 0 R /F2 4 0 R >> >> /Contents {content_obj_id} 0 R >>",
                page.width_pt, page.height_pt
            );
            objects.push(page_dict.into_bytes());

            let mut stream_obj = Vec::with_capacity(page.content.len() + 64);
            let header = format!("<< /Length {} >>\nstream\n", page.content.len());
            stream_obj.extend_from_slice(header.as_bytes());
            stream_obj.extend_from_slice(&page.content);
            if !page.content.ends_with(b"\n") {
                stream_obj.push(b'\n');
            }
            stream_obj.extend_from_slice(b"endstream");
            objects.push(stream_obj);
        }

        let mut out: Vec<u8> = Vec::with_capacity(4096 + self.pages.len() * 8192);
        out.extend_from_slice(b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n");

        let mut offsets: Vec<usize> = Vec::with_capacity(objects.len() + 1);
        offsets.push(0);

        for (idx, body) in objects.iter().enumerate() {
            offsets.push(out.len());
            let obj_num = idx + 1;
            let head = format!("{obj_num} 0 obj\n");
            out.extend_from_slice(head.as_bytes());
            out.extend_from_slice(body);
            out.extend_from_slice(b"\nendobj\n");
        }

        let xref_offset = out.len();
        let xref_head = format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1);
        out.extend_from_slice(xref_head.as_bytes());
        for off in offsets.iter().skip(1) {
            let line = format!("{off:010} 00000 n \n");
            out.extend_from_slice(line.as_bytes());
        }

        let trailer = format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref_offset}\n%%EOF\n",
            objects.len() + 1
        );
        out.extend_from_slice(trailer.as_bytes());
        out
    }
}

// ---------------------------------------------------------------------------
// Vector drawing stream builder
// ---------------------------------------------------------------------------

struct PdfStream {
    buf: String,
}

impl PdfStream {
    fn new() -> Self {
        Self { buf: String::with_capacity(4096) }
    }

    fn finish(self) -> Vec<u8> {
        self.buf.into_bytes()
    }

    fn save(&mut self) {
        self.buf.push_str("q\n");
    }

    fn restore(&mut self) {
        self.buf.push_str("Q\n");
    }

    fn stroke_rgb(&mut self, r: f64, g: f64, b: f64) {
        let _ = writeln!(self.buf, "{r:.3} {g:.3} {b:.3} RG");
    }

    fn fill_rgb(&mut self, r: f64, g: f64, b: f64) {
        let _ = writeln!(self.buf, "{r:.3} {g:.3} {b:.3} rg");
    }

    fn line_width(&mut self, w: f64) {
        let _ = writeln!(self.buf, "{w:.2} w");
    }

    fn dash(&mut self, on: f64, off: f64) {
        let _ = writeln!(self.buf, "[{on:.1} {off:.1}] 0 d");
    }

    fn solid(&mut self) {
        self.buf.push_str("[] 0 d\n");
    }

    fn line(&mut self, x1: f64, y1: f64, x2: f64, y2: f64) {
        let _ = writeln!(self.buf, "{x1:.2} {y1:.2} m {x2:.2} {y2:.2} l S");
    }

    fn rect_stroke(&mut self, x: f64, y: f64, w: f64, h: f64) {
        let _ = writeln!(self.buf, "{x:.2} {y:.2} {w:.2} {h:.2} re S");
    }

    fn rect_fill(&mut self, x: f64, y: f64, w: f64, h: f64) {
        let _ = writeln!(self.buf, "{x:.2} {y:.2} {w:.2} {h:.2} re f");
    }

    fn rect_fill_stroke(&mut self, x: f64, y: f64, w: f64, h: f64) {
        let _ = writeln!(self.buf, "{x:.2} {y:.2} {w:.2} {h:.2} re B");
    }

    fn poly_stroke(&mut self, pts: &[(f64, f64)], closed: bool) {
        if pts.len() < 2 {
            return;
        }
        let _ = write!(self.buf, "{:.2} {:.2} m", pts[0].0, pts[0].1);
        for &(x, y) in &pts[1..] {
            let _ = write!(self.buf, " {x:.2} {y:.2} l");
        }
        if closed {
            self.buf.push_str(" h S\n");
        } else {
            self.buf.push_str(" S\n");
        }
    }

    fn circle_stroke(&mut self, cx: f64, cy: f64, r: f64) {
        let k = 0.552_284_7 * r;
        let _ = writeln!(
            self.buf,
            "{:.2} {:.2} m {:.2} {:.2} {:.2} {:.2} {:.2} {:.2} c {:.2} {:.2} {:.2} {:.2} {:.2} {:.2} c {:.2} {:.2} {:.2} {:.2} {:.2} {:.2} c {:.2} {:.2} {:.2} {:.2} {:.2} {:.2} c S",
            cx + r, cy,
            cx + r, cy + k, cx + k, cy + r, cx, cy + r,
            cx - k, cy + r, cx - r, cy + k, cx - r, cy,
            cx - r, cy - k, cx - k, cy - r, cx, cy - r,
            cx + k, cy - r, cx + r, cy - k, cx + r, cy
        );
    }

    fn text(&mut self, x: f64, y: f64, size: f64, font: &str, s: &str) {
        let esc = pdf_escape(s);
        if esc.is_empty() {
            return;
        }
        let _ = writeln!(
            self.buf,
            "BT /{font} {size:.1} Tf {x:.2} {y:.2} Td ({esc}) Tj ET"
        );
    }
}

// ---------------------------------------------------------------------------
// Sheet frame & engineering title block
// ---------------------------------------------------------------------------

/// Draw the outer border, inner neatline, title block, north arrow, and return the drawable viewport.
fn draw_sheet_frame(
    s: &mut PdfStream,
    cfg: &PdfPlotConfig,
    sheet_title: &str,
    scale_text: &str,
    sheet_no: usize,
    total_sheets: usize,
    pw: f64,
    ph: f64,
) -> (f64, f64, f64, f64) {
    let margin = 10.0 * MM_TO_PT;
    let tb_w = 115.0 * MM_TO_PT;
    let tb_h = 34.0 * MM_TO_PT;

    // Outer border
    s.stroke_rgb(0.10, 0.12, 0.15);
    s.line_width(1.6);
    s.rect_stroke(margin, margin, pw - 2.0 * margin, ph - 2.0 * margin);

    // Inner neatline
    let inner = 3.0 * MM_TO_PT;
    s.line_width(0.6);
    s.rect_stroke(
        margin + inner,
        margin + inner,
        pw - 2.0 * (margin + inner),
        ph - 2.0 * (margin + inner),
    );

    // Title block at bottom-right
    let tb_x = pw - margin - inner - tb_w;
    let tb_y = margin + inner;
    s.fill_rgb(0.97, 0.98, 0.99);
    s.stroke_rgb(0.15, 0.18, 0.22);
    s.line_width(1.0);
    s.rect_fill_stroke(tb_x, tb_y, tb_w, tb_h);

    // Dividers inside title block
    s.line_width(0.5);
    s.line(tb_x, tb_y + tb_h * 0.56, tb_x + tb_w, tb_y + tb_h * 0.56);
    s.line(tb_x, tb_y + tb_h * 0.28, tb_x + tb_w, tb_y + tb_h * 0.28);
    s.line(tb_x + tb_w * 0.62, tb_y, tb_x + tb_w * 0.62, tb_y + tb_h * 0.56);

    s.fill_rgb(0.08, 0.10, 0.14);
    let proj_title = safe_label(&cfg.project_title, "PlanBOM MEP Shop Drawings");
    s.text(tb_x + 6.0, tb_y + tb_h - 14.0, 10.5, "F1", &proj_title);
    s.text(tb_x + 6.0, tb_y + tb_h * 0.56 + 6.0, 8.0, "F1", "MEP SHOP DRAWING - VECTOR PLOT");
    s.text(tb_x + 6.0, tb_y + tb_h * 0.28 + 7.0, 8.5, "F1", sheet_title);
    s.text(
        tb_x + 6.0,
        tb_y + 7.0,
        7.5,
        "F2",
        &format!("PAPER: {}  UNITS: mm", cfg.paper.code()),
    );
    s.text(
        tb_x + tb_w * 0.62 + 6.0,
        tb_y + tb_h * 0.28 + 7.0,
        8.0,
        "F2",
        &format!("SCALE: {scale_text}"),
    );
    s.text(
        tb_x + tb_w * 0.62 + 6.0,
        tb_y + 7.0,
        8.0,
        "F2",
        &format!("SHEET {sheet_no:02}/{total_sheets:02}"),
    );

    // North arrow at top-right inside neatline
    let na_x = pw - margin - inner - 16.0 * MM_TO_PT;
    let na_y = ph - margin - inner - 18.0 * MM_TO_PT;
    s.stroke_rgb(0.15, 0.18, 0.22);
    s.line_width(0.8);
    s.circle_stroke(na_x, na_y, 11.0);
    s.line(na_x, na_y - 9.0, na_x, na_y + 9.0);
    s.line(na_x, na_y + 9.0, na_x - 3.5, na_y + 3.0);
    s.line(na_x, na_y + 9.0, na_x + 3.5, na_y + 3.0);
    s.fill_rgb(0.10, 0.12, 0.15);
    s.text(na_x - 2.6, na_y + 13.0, 7.5, "F1", "N");

    // Drawable viewport (left, bottom, right, top)
    let vp_l = margin + inner + 8.0;
    let vp_b = margin + inner + tb_h + 10.0;
    let vp_r = pw - margin - inner - 8.0;
    let vp_t = ph - margin - inner - 10.0;
    (vp_l, vp_b, vp_r, vp_t)
}

// ---------------------------------------------------------------------------
// Colors by category / system
// ---------------------------------------------------------------------------

fn duct_rgb(sys: DuctSys) -> (f64, f64, f64) {
    match sys {
        DuctSys::Supply => (0.12, 0.28, 0.78),
        DuctSys::Return => (0.72, 0.12, 0.72),
        DuctSys::Exhaust => (0.12, 0.55, 0.24),
    }
}

fn duct_code(sys: DuctSys) -> &'static str {
    match sys {
        DuctSys::Supply => "SA",
        DuctSys::Return => "RA",
        DuctSys::Exhaust => "EA",
    }
}

fn pipe_rgb(sys: PipeSys) -> (f64, f64, f64) {
    match sys {
        PipeSys::HwSupply => (0.82, 0.14, 0.55),
        PipeSys::HwReturn => (0.11, 0.49, 0.84),
        PipeSys::ColdWater => (0.00, 0.61, 0.42),
        PipeSys::HotWater => (0.88, 0.42, 0.00),
        PipeSys::Sanitary => (0.52, 0.35, 0.16),
        PipeSys::Fire => (0.82, 0.06, 0.06),
    }
}

fn pipe_code(sys: PipeSys) -> &'static str {
    match sys {
        PipeSys::HwSupply => "HWS",
        PipeSys::HwReturn => "HWR",
        PipeSys::ColdWater => "CW",
        PipeSys::HotWater => "HW",
        PipeSys::Sanitary => "SAN",
        PipeSys::Fire => "FP",
    }
}

// ---------------------------------------------------------------------------
// Sheet 1..L: 2D Floor Plan
// ---------------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
fn draw_plan_sheet(
    s: &mut PdfStream,
    proj: &Project,
    cfg: &PdfPlotConfig,
    level_idx: usize,
    level_name: &str,
    level_elev: f32,
    sheet_no: usize,
    total_sheets: usize,
    pw: f64,
    ph: f64,
) {
    let (lo, hi) = proj
        .bounds(Some(level_idx))
        .unwrap_or((p2(0.0, 0.0), p2(12_000.0, 8_000.0)));
    let pad = 1200.0;
    let model_w = ((hi.x - lo.x) as f64 + 2.0 * pad).max(4000.0);
    let model_h = ((hi.y - lo.y) as f64 + 2.0 * pad).max(3000.0);
    let cx = (lo.x + hi.x) as f64 * 0.5;
    let cy = (lo.y + hi.y) as f64 * 0.5;

    let prelim_scale = format!("1:{}", cfg.scale_denom.max(1));
    let (vp_l, vp_b, vp_r, vp_t) = draw_sheet_frame(
        s,
        cfg,
        &format!("PLAN: {level_name} (FL+{level_elev:.0})"),
        &prelim_scale,
        sheet_no,
        total_sheets,
        pw,
        ph,
    );

    let vp_w = (vp_r - vp_l).max(100.0);
    let vp_h = (vp_t - vp_b).max(100.0);
    let fit_scale = (vp_w / model_w).min(vp_h / model_h);
    let vp_cx = (vp_l + vp_r) * 0.5;
    let vp_cy = (vp_b + vp_t) * 0.5;
    let to_pt = |p: P2| -> (f64, f64) {
        (vp_cx + (p.x as f64 - cx) * fit_scale, vp_cy + (p.y as f64 - cy) * fit_scale)
    };

    // Draw scale bar at bottom-left above title block line
    let bar_mm = 5000.0_f64;
    let bar_pt = (bar_mm * fit_scale).clamp(24.0, 140.0);
    let sb_x = vp_l + 6.0;
    let sb_y = vp_b - 18.0;
    s.stroke_rgb(0.15, 0.18, 0.22);
    s.line_width(1.0);
    s.line(sb_x, sb_y, sb_x + bar_pt, sb_y);
    s.line(sb_x, sb_y - 3.0, sb_x, sb_y + 3.0);
    s.line(sb_x + bar_pt, sb_y - 3.0, sb_x + bar_pt, sb_y + 3.0);
    s.fill_rgb(0.15, 0.18, 0.22);
    s.text(sb_x, sb_y + 5.0, 6.5, "F2", "0");
    s.text(sb_x + bar_pt - 12.0, sb_y + 5.0, 6.5, "F2", "5m");

    // Draw elements in layering order
    let mut xs_grid: Vec<f64> = Vec::new();
    let mut ys_grid: Vec<f64> = Vec::new();

    for e in &proj.elements {
        if e.level != level_idx && e.cat() != Cat::Grid {
            continue;
        }
        match &e.kind {
            Kind::Grid { a, b, label } => {
                let pa = to_pt(*a);
                let pb = to_pt(*b);
                s.save();
                s.stroke_rgb(0.65, 0.68, 0.72);
                s.line_width(0.35);
                s.dash(4.0, 3.0);
                s.line(pa.0, pa.1, pb.0, pb.1);
                s.solid();
                s.stroke_rgb(0.35, 0.38, 0.42);
                s.line_width(0.5);
                s.circle_stroke(pa.0, pa.1, 6.5);
                s.fill_rgb(0.20, 0.22, 0.25);
                let gl = safe_label(label, "G");
                s.text(pa.0 - 2.5, pa.1 - 2.5, 6.0, "F1", &gl);
                s.restore();
                if (pa.0 - pb.0).abs() < 2.0 {
                    xs_grid.push(pa.0);
                } else if (pa.1 - pb.1).abs() < 2.0 {
                    ys_grid.push(pa.1);
                }
            }
            Kind::Room { a, b, name, num } => {
                let pa = to_pt(*a);
                let pb = to_pt(*b);
                let x = pa.0.min(pb.0);
                let y = pa.1.min(pb.1);
                let w = (pa.0 - pb.0).abs();
                let h = (pa.1 - pb.1).abs();
                s.save();
                s.stroke_rgb(0.75, 0.78, 0.82);
                s.line_width(0.3);
                s.dash(2.0, 2.0);
                s.rect_stroke(x, y, w, h);
                s.solid();
                s.fill_rgb(0.38, 0.42, 0.48);
                let rl = safe_label(name, "ROOM");
                s.text(x + w * 0.5 - 12.0, y + h * 0.5, 6.5, "F1", &rl);
                if !num.is_empty() {
                    let rn = safe_label(num, "");
                    s.text(x + w * 0.5 - 8.0, y + h * 0.5 - 8.0, 5.5, "F2", &rn);
                }
                s.restore();
            }
            _ => {}
        }
    }

    // Overall dimension chain across plan bounds
    let b_bl = to_pt(lo);
    let b_tr = to_pt(hi);
    s.save();
    s.stroke_rgb(0.35, 0.38, 0.44);
    s.line_width(0.45);
    let dim_y = b_bl.1 - 12.0;
    s.line(b_bl.0, dim_y, b_tr.0, dim_y);
    s.line(b_bl.0, dim_y - 3.0, b_bl.0, dim_y + 3.0);
    s.line(b_tr.0, dim_y - 3.0, b_tr.0, dim_y + 3.0);
    s.fill_rgb(0.25, 0.28, 0.34);
    s.text(
        (b_bl.0 + b_tr.0) * 0.5 - 14.0,
        dim_y + 2.5,
        6.0,
        "F2",
        &format!("{:.0} mm", (hi.x - lo.x).max(0.0)),
    );
    s.restore();

    // Architecture layer (walls, columns, doors, windows)
    for e in &proj.elements {
        if e.level != level_idx {
            continue;
        }
        match &e.kind {
            Kind::Wall { a, b, t, .. } => {
                let pts: Vec<(f64, f64)> = band(*a, *b, *t, 0.0, 0.0).iter().map(|p| to_pt(*p)).collect();
                s.stroke_rgb(0.22, 0.24, 0.28);
                s.line_width(0.9);
                s.poly_stroke(&pts, true);
            }
            Kind::Column { p, w, d, .. } => {
                let pts: Vec<(f64, f64)> = rect_corners(*p, *w, *d, 0.0).iter().map(|c| to_pt(*c)).collect();
                s.stroke_rgb(0.15, 0.17, 0.20);
                s.line_width(0.9);
                s.poly_stroke(&pts, true);
            }
            Kind::Door { host, d, w, .. } => {
                if let Some((c, dir, th, _)) = proj.host_frame(*host, *d) {
                    let a = c - dir * (*w * 0.5);
                    let b = c + dir * (*w * 0.5);
                    let pts: Vec<(f64, f64)> = band(a, b, th, 0.0, 0.0).iter().map(|p| to_pt(*p)).collect();
                    s.stroke_rgb(0.45, 0.30, 0.15);
                    s.line_width(0.5);
                    s.poly_stroke(&pts, true);
                }
            }
            Kind::Window { host, d, w, .. } => {
                if let Some((c, dir, th, _)) = proj.host_frame(*host, *d) {
                    let a = c - dir * (*w * 0.5);
                    let b = c + dir * (*w * 0.5);
                    let pts: Vec<(f64, f64)> = band(a, b, th * 0.5, 0.0, 0.0).iter().map(|p| to_pt(*p)).collect();
                    s.stroke_rgb(0.18, 0.55, 0.78);
                    s.line_width(0.5);
                    s.poly_stroke(&pts, true);
                }
            }
            _ => {}
        }
    }

    // MEP & annotation layer
    for e in &proj.elements {
        if e.level != level_idx {
            continue;
        }
        match &e.kind {
            Kind::Duct { a, b, w, h, z, sys } => {
                let (r, g, bl) = duct_rgb(*sys);
                let pts: Vec<(f64, f64)> = band(*a, *b, *w, 0.0, 0.0).iter().map(|p| to_pt(*p)).collect();
                s.stroke_rgb(r, g, bl);
                s.line_width(1.1);
                s.poly_stroke(&pts, true);
                // Centerline
                let pa = to_pt(*a);
                let pb = to_pt(*b);
                s.line_width(0.35);
                s.dash(3.0, 2.0);
                s.line(pa.0, pa.1, pb.0, pb.1);
                s.solid();
                // Auto annotation tag
                let mid = ((pa.0 + pb.0) * 0.5, (pa.1 + pb.1) * 0.5);
                let tag = format!("{} {:.0}x{:.0} BOP+{:.0}", duct_code(*sys), w, h, z);
                s.fill_rgb(r, g, bl);
                s.text(mid.0 + 2.0, mid.1 + 3.0, 5.5, "F2", &tag);
            }
            Kind::Pipe { a, b, dia, z, sys } => {
                let (r, g, bl) = pipe_rgb(*sys);
                let pa = to_pt(*a);
                let pb = to_pt(*b);
                s.stroke_rgb(r, g, bl);
                s.line_width(1.0);
                s.line(pa.0, pa.1, pb.0, pb.1);
                let mid = ((pa.0 + pb.0) * 0.5, (pa.1 + pb.1) * 0.5);
                let tag = format!("{} DN{:.0} FL+{:.0}", pipe_code(*sys), dia, z);
                s.fill_rgb(r, g, bl);
                s.text(mid.0 + 2.0, mid.1 + 2.5, 5.2, "F2", &tag);
            }
            Kind::Tray { a, b, w, h, z } => {
                let pts: Vec<(f64, f64)> = band(*a, *b, *w, 0.0, 0.0).iter().map(|p| to_pt(*p)).collect();
                s.stroke_rgb(0.45, 0.35, 0.12);
                s.line_width(0.8);
                s.poly_stroke(&pts, true);
                let pa = to_pt(*a);
                let pb = to_pt(*b);
                let mid = ((pa.0 + pb.0) * 0.5, (pa.1 + pb.1) * 0.5);
                s.fill_rgb(0.45, 0.35, 0.12);
                s.text(mid.0 + 2.0, mid.1 + 2.5, 5.0, "F2", &format!("CT {:.0}x{:.0} +{:.0}", w, h, z));
            }
            Kind::Equip { p, w, d, rot, et, name, .. } => {
                let pts: Vec<(f64, f64)> = rect_corners(*p, *w, *d, *rot).iter().map(|c| to_pt(*c)).collect();
                s.stroke_rgb(0.18, 0.25, 0.45);
                s.line_width(1.1);
                s.poly_stroke(&pts, true);
                let c = to_pt(*p);
                let label = safe_label(name, et.prefix());
                s.fill_rgb(0.18, 0.25, 0.45);
                s.text(c.0 - 8.0, c.1 - 2.0, 5.8, "F1", &label);
            }
            Kind::Panel { p, w, d, rot, name, .. } => {
                let pts: Vec<(f64, f64)> = rect_corners(*p, *w, *d, *rot).iter().map(|c| to_pt(*c)).collect();
                s.stroke_rgb(0.75, 0.45, 0.05);
                s.line_width(1.0);
                s.poly_stroke(&pts, true);
                let c = to_pt(*p);
                s.fill_rgb(0.75, 0.45, 0.05);
                s.text(c.0 - 6.0, c.1 - 2.0, 5.2, "F1", &safe_label(name, "PNL"));
            }
            Kind::Terminal { p, size, flow, sys, .. } => {
                let (r, g, bl) = duct_rgb(*sys);
                let pts: Vec<(f64, f64)> = rect_corners(*p, *size, *size, 0.0).iter().map(|c| to_pt(*c)).collect();
                s.stroke_rgb(r, g, bl);
                s.line_width(0.8);
                s.poly_stroke(&pts, true);
                let c = to_pt(*p);
                s.fill_rgb(r, g, bl);
                s.text(c.0 + 4.0, c.1 - 2.0, 4.8, "F2", &format!("{flow:.0}CMH"));
            }
            Kind::Sprinkler { p, .. } => {
                let c = to_pt(*p);
                s.stroke_rgb(0.80, 0.08, 0.08);
                s.line_width(0.7);
                s.circle_stroke(c.0, c.1, 3.2);
            }
            Kind::Light { p, w, d, rot, .. } => {
                let pts: Vec<(f64, f64)> = rect_corners(*p, *w, *d, *rot).iter().map(|c| to_pt(*c)).collect();
                s.stroke_rgb(0.78, 0.62, 0.08);
                s.line_width(0.6);
                s.poly_stroke(&pts, true);
            }
            Kind::Dim { a, b, .. } => {
                let pa = to_pt(*a);
                let pb = to_pt(*b);
                s.stroke_rgb(0.30, 0.30, 0.30);
                s.line_width(0.45);
                s.line(pa.0, pa.1, pb.0, pb.1);
            }
            Kind::Text { p, s: txt, .. } => {
                let c = to_pt(*p);
                let clean = pdf_ascii(txt);
                if !clean.is_empty() {
                    s.fill_rgb(0.10, 0.10, 0.10);
                    s.text(c.0, c.1, 6.0, "F1", &clean);
                }
            }
            _ => {}
        }
    }

    let _ = (xs_grid, ys_grid);
}

// ---------------------------------------------------------------------------
// Riser diagram sheet
// ---------------------------------------------------------------------------

fn draw_riser_sheet(
    s: &mut PdfStream,
    proj: &Project,
    cfg: &PdfPlotConfig,
    sheet_no: usize,
    total_sheets: usize,
    pw: f64,
    ph: f64,
) {
    let (vp_l, vp_b, vp_r, vp_t) = draw_sheet_frame(
        s,
        cfg,
        "MEP VERTICAL RISER DIAGRAM",
        "NTS",
        sheet_no,
        total_sheets,
        pw,
        ph,
    );

    let level_count = proj.levels.len().max(1);
    let y_bot = vp_b + 36.0;
    let y_top = vp_t - 40.0;
    let step_y = if level_count > 1 {
        (y_top - y_bot) / (level_count - 1) as f64
    } else {
        0.0
    };

    // Draw level datum lines
    for i in 0..level_count {
        let y = if level_count > 1 {
            y_bot + i as f64 * step_y
        } else {
            (y_bot + y_top) * 0.5
        };
        let (lname, elev) = proj
            .levels
            .get(i)
            .map(|l| (safe_label(&l.name, &format!("L{}", i + 1)), l.elev))
            .unwrap_or_else(|| (format!("L{}", i + 1), 0.0));

        s.save();
        s.stroke_rgb(0.65, 0.68, 0.74);
        s.line_width(0.5);
        s.dash(5.0, 3.0);
        s.line(vp_l + 55.0, y, vp_r - 20.0, y);
        s.solid();
        s.restore();

        s.fill_rgb(0.12, 0.14, 0.18);
        s.text(vp_l + 8.0, y + 3.0, 8.0, "F1", &lname);
        s.text(vp_l + 8.0, y - 8.0, 6.8, "F2", &format!("FL+{elev:.0}"));
    }

    // Vertical riser trunks
    let trunks: [(&str, (f64, f64, f64), f64); 5] = [
        ("SA DUCT", duct_rgb(DuctSys::Supply), 0.22),
        ("RA DUCT", duct_rgb(DuctSys::Return), 0.36),
        ("HWS PIPE", pipe_rgb(PipeSys::HwSupply), 0.50),
        ("CW PIPE", pipe_rgb(PipeSys::ColdWater), 0.64),
        ("FP PIPE", pipe_rgb(PipeSys::Fire), 0.78),
    ];

    for (label, (r, g, b), frac) in trunks {
        let x = vp_l + (vp_r - vp_l) * frac;
        s.stroke_rgb(r, g, b);
        s.line_width(2.0);
        s.line(x, y_bot - 14.0, x, y_top + 14.0);
        s.fill_rgb(r, g, b);
        s.text(x - 18.0, y_top + 20.0, 7.0, "F1", label);

        for i in 0..level_count {
            let y = if level_count > 1 {
                y_bot + i as f64 * step_y
            } else {
                (y_bot + y_top) * 0.5
            };
            s.line_width(0.9);
            s.line(x, y, x + 22.0, y);
            s.circle_stroke(x, y, 2.5);
        }
    }

    // Per-level equipment & terminal counts on the right
    for i in 0..level_count {
        let y = if level_count > 1 {
            y_bot + i as f64 * step_y
        } else {
            (y_bot + y_top) * 0.5
        };
        let n_duct = proj.elements.iter().filter(|e| e.level == i && e.cat() == Cat::Duct).count();
        let n_pipe = proj.elements.iter().filter(|e| e.level == i && e.cat() == Cat::Pipe).count();
        let n_term = proj.elements.iter().filter(|e| e.level == i && e.cat() == Cat::Terminal).count();
        let n_equip = proj.elements.iter().filter(|e| e.level == i && e.cat() == Cat::Equip).count();
        let summary = format!("DUCT:{n_duct}  PIPE:{n_pipe}  TERM:{n_term}  EQ:{n_equip}");
        s.fill_rgb(0.16, 0.18, 0.22);
        s.text(vp_r - 150.0, y + 4.0, 6.8, "F2", &summary);
    }
}

// ---------------------------------------------------------------------------
// Schedule & legend sheet
// ---------------------------------------------------------------------------

fn draw_schedule_sheet(
    s: &mut PdfStream,
    proj: &Project,
    cfg: &PdfPlotConfig,
    sheet_no: usize,
    total_sheets: usize,
    pw: f64,
    ph: f64,
) {
    let (vp_l, vp_b, vp_r, vp_t) = draw_sheet_frame(
        s,
        cfg,
        "SCHEDULE & LEGEND",
        "NTS",
        sheet_no,
        total_sheets,
        pw,
        ph,
    );

    // Aggregate element counts & total lengths by (category code, spec)
    let mut rows: BTreeMap<(&'static str, String), (usize, f64)> = BTreeMap::new();
    for e in &proj.elements {
        let (cat_code, spec, len_m) = summarize_element(e);
        let entry = rows.entry((cat_code, spec)).or_insert((0, 0.0));
        entry.0 += 1;
        entry.1 += len_m;
    }

    let tbl_x = vp_l + 8.0;
    let tbl_w = (vp_r - vp_l) * 0.62;
    let row_h = 16.0;
    let mut y = vp_t - 18.0;

    // Header bar
    s.fill_rgb(0.16, 0.22, 0.30);
    s.stroke_rgb(0.16, 0.22, 0.30);
    s.line_width(0.8);
    s.rect_fill_stroke(tbl_x, y - row_h, tbl_w, row_h);
    s.fill_rgb(1.0, 1.0, 1.0);
    s.text(tbl_x + 6.0, y - 11.5, 7.5, "F1", "CATEGORY");
    s.text(tbl_x + tbl_w * 0.24, y - 11.5, 7.5, "F1", "SPEC / SIZE");
    s.text(tbl_x + tbl_w * 0.68, y - 11.5, 7.5, "F1", "COUNT");
    s.text(tbl_x + tbl_w * 0.82, y - 11.5, 7.5, "F1", "LEN (m)");
    y -= row_h;

    for (idx, ((cat_code, spec), (cnt, len_m))) in rows.iter().enumerate() {
        if y - row_h < vp_b + 8.0 {
            break;
        }
        if idx % 2 == 1 {
            s.fill_rgb(0.95, 0.96, 0.98);
            s.rect_fill(tbl_x, y - row_h, tbl_w, row_h);
        }
        s.stroke_rgb(0.75, 0.78, 0.82);
        s.line_width(0.4);
        s.rect_stroke(tbl_x, y - row_h, tbl_w, row_h);

        s.fill_rgb(0.12, 0.14, 0.18);
        s.text(tbl_x + 6.0, y - 11.5, 6.8, "F2", cat_code);
        s.text(tbl_x + tbl_w * 0.24, y - 11.5, 6.8, "F2", spec);
        s.text(tbl_x + tbl_w * 0.68, y - 11.5, 6.8, "F2", &cnt.to_string());
        let len_str = if *len_m > 0.001 {
            format!("{len_m:.2}")
        } else {
            "-".to_string()
        };
        s.text(tbl_x + tbl_w * 0.82, y - 11.5, 6.8, "F2", &len_str);
        y -= row_h;
    }

    // Legend box on the right
    let lg_x = tbl_x + tbl_w + 18.0;
    let lg_w = (vp_r - lg_x - 8.0).max(100.0);
    let mut ly = vp_t - 18.0;
    s.fill_rgb(0.16, 0.22, 0.30);
    s.rect_fill(lg_x, ly - row_h, lg_w, row_h);
    s.fill_rgb(1.0, 1.0, 1.0);
    s.text(lg_x + 6.0, ly - 11.5, 7.5, "F1", "LEGEND / SYMBOLS");
    ly -= row_h + 10.0;

    let legend_items: [(&str, (f64, f64, f64)); 8] = [
        ("Supply Air Duct (SA)", duct_rgb(DuctSys::Supply)),
        ("Return Air Duct (RA)", duct_rgb(DuctSys::Return)),
        ("Exhaust Air Duct (EA)", duct_rgb(DuctSys::Exhaust)),
        ("Hydronic Supply Pipe (HWS)", pipe_rgb(PipeSys::HwSupply)),
        ("Hydronic Return Pipe (HWR)", pipe_rgb(PipeSys::HwReturn)),
        ("Domestic Cold Water (CW)", pipe_rgb(PipeSys::ColdWater)),
        ("Fire Protection (FP)", pipe_rgb(PipeSys::Fire)),
        ("Cable Tray (CT)", (0.45, 0.35, 0.12)),
    ];

    for (label, (r, g, b)) in legend_items {
        if ly < vp_b + 12.0 {
            break;
        }
        s.stroke_rgb(r, g, b);
        s.line_width(2.0);
        s.line(lg_x + 6.0, ly, lg_x + 32.0, ly);
        s.fill_rgb(0.15, 0.18, 0.22);
        s.text(lg_x + 40.0, ly - 2.5, 6.8, "F1", label);
        ly -= 16.0;
    }
}

fn summarize_element(e: &Element) -> (&'static str, String, f64) {
    let len_m = e.length() as f64 / 1000.0;
    match &e.kind {
        Kind::Wall { wt, .. } => ("WALL", format!("{wt:?}"), len_m),
        Kind::Door { w, h, .. } => ("DOOR", format!("{w:.0}x{h:.0}"), 0.0),
        Kind::Window { w, h, .. } => ("WINDOW", format!("{w:.0}x{h:.0}"), 0.0),
        Kind::Column { w, d, .. } => ("COLUMN", format!("{w:.0}x{d:.0}"), 0.0),
        Kind::Duct { w, h, sys, .. } => ("DUCT", format!("{} {w:.0}x{h:.0}", duct_code(*sys)), len_m),
        Kind::Pipe { dia, sys, .. } => ("PIPE", format!("{} DN{dia:.0}", pipe_code(*sys)), len_m),
        Kind::Tray { w, h, .. } => ("TRAY", format!("{w:.0}x{h:.0}"), len_m),
        Kind::Terminal { size, sys, .. } => ("TERMINAL", format!("{} {size:.0}x{size:.0}", duct_code(*sys)), 0.0),
        Kind::Equip { et, .. } => ("EQUIP", et.prefix().to_string(), 0.0),
        Kind::Sprinkler { .. } => ("SPRINKLER", "K80".to_string(), 0.0),
        Kind::Light { w, d, .. } => ("LIGHT", format!("{w:.0}x{d:.0}"), 0.0),
        Kind::Panel { .. } => ("PANEL", "DB".to_string(), 0.0),
        Kind::Room { .. } => ("ROOM", "ZONE".to_string(), 0.0),
        Kind::Grid { .. } => ("GRID", "AXIS".to_string(), 0.0),
        Kind::Dim { .. } => ("DIM", "LINEAR".to_string(), 0.0),
        Kind::Text { .. } => ("TEXT", "NOTE".to_string(), 0.0),
    }
}

// ---------------------------------------------------------------------------
// Unit tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{EquipType, WallType};

    fn sample_project() -> Project {
        let mut p = Project::blank();
        p.add(0, Kind::Grid { a: p2(0.0, -1000.0), b: p2(0.0, 9000.0), label: "A".into() });
        p.add(0, Kind::Grid { a: p2(10_000.0, -1000.0), b: p2(10_000.0, 9000.0), label: "B".into() });
        p.add(0, Kind::Wall { a: p2(0.0, 0.0), b: p2(10_000.0, 0.0), t: 300.0, h: 3600.0, wt: WallType::Ext300 });
        p.add(0, Kind::Duct { a: p2(1000.0, 3000.0), b: p2(9000.0, 3000.0), w: 400.0, h: 300.0, z: 2800.0, sys: DuctSys::Supply });
        p.add(0, Kind::Pipe { a: p2(1000.0, 5000.0), b: p2(9000.0, 5000.0), dia: 50.0, z: 2600.0, sys: PipeSys::HwSupply });
        p.add(0, Kind::Terminal { p: p2(5000.0, 3000.0), size: 600.0, flow: 450.0, z: 2700.0, sys: DuctSys::Supply });
        p.add(0, Kind::Equip { p: p2(1500.0, 1500.0), w: 1200.0, d: 600.0, h: 300.0, rot: 0.0, et: EquipType::Fcu, name: "FCU-1".into() });
        p.add(1, Kind::Duct { a: p2(1000.0, 3000.0), b: p2(8000.0, 3000.0), w: 350.0, h: 250.0, z: 2800.0, sys: DuctSys::Return });
        p
    }

    #[test]
    fn pdf_header_footer_and_xref_are_valid() {
        let proj = sample_project();
        let bytes = export_project_pdf(&proj, &PdfPlotConfig::default());
        let text = String::from_utf8_lossy(&bytes);

        assert!(text.starts_with("%PDF-1.4\n"), "missing PDF 1.4 header");
        assert!(text.trim_end().ends_with("%%EOF"), "missing %%EOF footer");
        assert!(text.contains("xref\n"), "missing xref table");
        assert!(text.contains("trailer\n"), "missing trailer");

        let startxref_pos = text.rfind("startxref\n").expect("missing startxref");
        let after = &text[startxref_pos + "startxref\n".len()..];
        let xref_off: usize = after.lines().next().unwrap().trim().parse().expect("invalid startxref offset");
        assert_eq!(&bytes[xref_off..xref_off + 4], b"xref", "startxref does not point to xref");
    }

    #[test]
    fn pdf_page_count_includes_plans_riser_and_schedule() {
        let proj = sample_project();
        let cfg = PdfPlotConfig::default();
        let bytes = export_project_pdf(&proj, &cfg);
        let pages = count_pdf_pages(&bytes);
        assert!(pages >= 3, "expected >= 3 pages, got {pages}");
        assert_eq!(pages, proj.levels.len() + 2);
    }

    #[test]
    fn pdf_contains_vector_operators_and_mep_annotations() {
        let proj = sample_project();
        let bytes = export_project_pdf(&proj, &PdfPlotConfig::default());
        let text = String::from_utf8_lossy(&bytes);

        assert!(text.contains(" m ") || text.contains(" m\n"));
        assert!(text.contains(" l ") || text.contains(" l\n"));
        assert!(text.contains(" S\n"));
        assert!(text.contains(" re "));
        assert!(text.contains("SA 400x300 BOP+2800"));
        assert!(text.contains("HWS DN50 FL+2600"));
    }

    #[test]
    fn paper_size_sets_mediabox_dimensions() {
        let proj = sample_project();
        let a3 = export_project_pdf(&proj, &PdfPlotConfig { paper: PaperSize::A3Landscape, ..Default::default() });
        let a1 = export_project_pdf(&proj, &PdfPlotConfig { paper: PaperSize::A1Landscape, ..Default::default() });
        let a3_txt = String::from_utf8_lossy(&a3);
        let a1_txt = String::from_utf8_lossy(&a1);
        assert!(a3_txt.contains("/MediaBox [0 0 1190.55 841.89]"));
        assert!(a1_txt.contains("/MediaBox [0 0 2383.94 1683.78]"));
    }
}
