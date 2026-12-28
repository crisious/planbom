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

/// Text rendering mode for PDF vector output.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum PdfTextMode {
    Base14Ascii,
    VectorHangulOutline,
}

/// Cutting plane axis for cross-section sheets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum SectionAxis {
    LongitudinalX,
    TransverseY,
}

/// Extended options for full construction-set PDF export (sections, mech detail, spool ISO, Hangul outlines).
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct PdfPlotExtOptions {
    pub project_name: String,
    pub include_sections: bool,
    pub include_mech_detail: bool,
    pub include_spool_iso: bool,
    pub include_sld: bool,
    pub max_spool_sheets: usize,
    pub text_mode: PdfTextMode,
}

impl Default for PdfPlotExtOptions {
    fn default() -> Self {
        Self {
            project_name: "기계설비 시공도".to_string(),
            include_sections: true,
            include_mech_detail: true,
            include_spool_iso: true,
            include_sld: true,
            max_spool_sheets: 4,
            text_mode: PdfTextMode::VectorHangulOutline,
        }
    }
}

/// Export extended multi-page vector PDF including Hangul vector outlines,
/// longitudinal/transverse sections, mechanical room detail, and spool isometric sheets.
pub fn export_project_pdf_ext(proj: &Project, opts: &PdfPlotExtOptions) -> Vec<u8> {
    let cfg = PdfPlotConfig {
        paper: PaperSize::A3Landscape,
        scale_denom: 100,
        project_title: opts.project_name.clone(),
        include_riser_diagram: true,
        include_schedule_sheet: true,
    };
    let (pw, ph) = cfg.paper.size_pt();
    let mut doc = PdfDoc::new();

    let total_plan_sheets = proj.levels.len().max(1);
    let section_sheets = if opts.include_sections { 2 } else { 0 };
    let mech_sheets = if opts.include_mech_detail { 1 } else { 0 };

    let spool_report = if opts.include_spool_iso {
        Some(crate::fabspool::analyze_fab_spools(proj))
    } else {
        None
    };
    let spool_views = spool_report
        .as_ref()
        .map(|r| crate::fabspool::build_spool_iso_views(proj, r))
        .unwrap_or_default();
    let spools_per_sheet = 4usize;
    let spool_sheets = if opts.include_spool_iso && !spool_views.is_empty() && opts.max_spool_sheets > 0 {
        spool_views.len().div_ceil(spools_per_sheet).min(opts.max_spool_sheets)
    } else {
        0
    };
    let sld_sheets = if opts.include_sld { 1 } else { 0 };

    let total_sheets = total_plan_sheets
        + usize::from(cfg.include_riser_diagram)
        + usize::from(cfg.include_schedule_sheet)
        + section_sheets
        + mech_sheets
        + spool_sheets
        + sld_sheets;

    // 1..L: Floor plan sheets
    for li in 0..total_plan_sheets {
        let level_name = proj
            .levels
            .get(li)
            .map(|l| safe_label(&l.name, &format!("LEVEL {}", li + 1)))
            .unwrap_or_else(|| format!("LEVEL {}", li + 1));
        let level_elev = proj.levels.get(li).map(|l| l.elev).unwrap_or(0.0);
        let mut s = PdfStream::new();
        draw_plan_sheet(
            &mut s,
            proj,
            &cfg,
            li,
            &level_name,
            level_elev,
            li + 1,
            total_sheets,
            pw,
            ph,
        );
        if opts.text_mode == PdfTextMode::VectorHangulOutline {
            draw_hangul_sheet_banner(&mut s, &opts.project_name, &format!("{} 평면도", level_name), pw, ph);
        }
        doc.add_page(pw, ph, s.finish());
    }

    let mut next_sheet = total_plan_sheets + 1;

    // Riser diagram
    if cfg.include_riser_diagram {
        let mut s = PdfStream::new();
        draw_riser_sheet(&mut s, proj, &cfg, next_sheet, total_sheets, pw, ph);
        if opts.text_mode == PdfTextMode::VectorHangulOutline {
            draw_hangul_sheet_banner(&mut s, &opts.project_name, "계통 입상도", pw, ph);
        }
        doc.add_page(pw, ph, s.finish());
        next_sheet += 1;
    }

    // Schedule & legend
    if cfg.include_schedule_sheet {
        let mut s = PdfStream::new();
        draw_schedule_sheet(&mut s, proj, &cfg, next_sheet, total_sheets, pw, ph);
        if opts.text_mode == PdfTextMode::VectorHangulOutline {
            draw_hangul_sheet_banner(&mut s, &opts.project_name, "물량표 및 범례", pw, ph);
        }
        doc.add_page(pw, ph, s.finish());
        next_sheet += 1;
    }

    // Section sheets (LongitudinalX & TransverseY)
    if opts.include_sections {
        for axis in [SectionAxis::LongitudinalX, SectionAxis::TransverseY] {
            let mut s = PdfStream::new();
            draw_section_sheet(&mut s, proj, &cfg, opts, axis, next_sheet, total_sheets, pw, ph);
            doc.add_page(pw, ph, s.finish());
            next_sheet += 1;
        }
    }

    // Mechanical room / core detail sheet
    if opts.include_mech_detail {
        let mut s = PdfStream::new();
        draw_mech_detail_sheet(&mut s, proj, &cfg, opts, next_sheet, total_sheets, pw, ph);
        doc.add_page(pw, ph, s.finish());
        next_sheet += 1;
    }

    // Spool isometric fabrication sheets
    if spool_sheets > 0 {
        for si in 0..spool_sheets {
            let start = si * spools_per_sheet;
            let end = (start + spools_per_sheet).min(spool_views.len());
            let mut s = PdfStream::new();
            draw_spool_iso_sheet(
                &mut s,
                &cfg,
                opts,
                &spool_views[start..end],
                si + 1,
                next_sheet,
                total_sheets,
                pw,
                ph,
            );
            doc.add_page(pw, ph, s.finish());
            next_sheet += 1;
        }
    }

    // Electrical Single-Line Diagram (SLD) sheet
    if opts.include_sld {
        let report = crate::kecpanel::evaluate_kec_panels(proj, crate::kecpanel::KecSupplyMode::LowVoltage);
        let mut s = PdfStream::new();
        draw_sld_sheet(&mut s, &cfg, opts, &report, next_sheet, total_sheets, pw, ph);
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
// Pure-Rust TrueType (NanumGothic) Hangul vector outline renderer
// ---------------------------------------------------------------------------

static NANUM_GOTHIC_TTF: &[u8] = include_bytes!("../assets/fonts/NanumGothic-Regular.ttf");

struct TtfFont<'a> {
    data: &'a [u8],
    units_per_em: u16,
    index_to_loc_format: i16,
    num_glyphs: u16,
    num_hmetrics: u16,
    cmap_off: usize,
    loca_off: usize,
    glyf_off: usize,
    hmtx_off: usize,
}

impl<'a> TtfFont<'a> {
    fn parse(data: &'a [u8]) -> Option<Self> {
        if data.len() < 12 {
            return None;
        }
        let num_tables = read_u16(data, 4)? as usize;
        let mut head_off = 0usize;
        let mut hhea_off = 0usize;
        let mut maxp_off = 0usize;
        let mut cmap_off = 0usize;
        let mut loca_off = 0usize;
        let mut glyf_off = 0usize;
        let mut hmtx_off = 0usize;

        for i in 0..num_tables {
            let rec = 12 + i * 16;
            if rec + 16 > data.len() {
                return None;
            }
            let tag = &data[rec..rec + 4];
            let off = read_u32(data, rec + 8)? as usize;
            match tag {
                b"head" => head_off = off,
                b"hhea" => hhea_off = off,
                b"maxp" => maxp_off = off,
                b"cmap" => cmap_off = off,
                b"loca" => loca_off = off,
                b"glyf" => glyf_off = off,
                b"hmtx" => hmtx_off = off,
                _ => {}
            }
        }
        if head_off == 0 || hhea_off == 0 || maxp_off == 0 || cmap_off == 0 || loca_off == 0 || glyf_off == 0 || hmtx_off == 0 {
            return None;
        }

        let units_per_em = read_u16(data, head_off + 18)?;
        if units_per_em == 0 {
            return None;
        }
        let index_to_loc_format = read_i16(data, head_off + 50)?;
        let num_hmetrics = read_u16(data, hhea_off + 34)?;
        let num_glyphs = read_u16(data, maxp_off + 4)?;

        Some(Self {
            data,
            units_per_em,
            index_to_loc_format,
            num_glyphs,
            num_hmetrics,
            cmap_off,
            loca_off,
            glyf_off,
            hmtx_off,
        })
    }

    fn glyph_id(&self, ch: char) -> Option<u16> {
        let cp = ch as u32;
        let num_tables = read_u16(self.data, self.cmap_off + 2)? as usize;
        let mut best_off: Option<(usize, u16)> = None;
        for i in 0..num_tables {
            let rec = self.cmap_off + 4 + i * 8;
            let plat = read_u16(self.data, rec)?;
            let enc = read_u16(self.data, rec + 2)?;
            let rel = read_u32(self.data, rec + 4)? as usize;
            let sub_off = self.cmap_off + rel;
            let fmt = read_u16(self.data, sub_off)?;
            if fmt == 12 && (plat == 3 || plat == 0) {
                best_off = Some((sub_off, 12));
                break;
            }
            if fmt == 4 && ((plat == 3 && enc == 1) || plat == 0) && best_off.is_none() {
                best_off = Some((sub_off, 4));
            }
        }
        let (sub_off, fmt) = best_off?;
        if fmt == 12 {
            let num_groups = read_u32(self.data, sub_off + 12)? as usize;
            for g in 0..num_groups {
                let rec = sub_off + 16 + g * 12;
                let start_c = read_u32(self.data, rec)?;
                let end_c = read_u32(self.data, rec + 4)?;
                if cp >= start_c && cp <= end_c {
                    let start_g = read_u32(self.data, rec + 8)?;
                    return Some((start_g + (cp - start_c)) as u16);
                }
            }
            None
        } else {
            if cp > 0xFFFF {
                return None;
            }
            let c = cp as u16;
            let seg_count_x2 = read_u16(self.data, sub_off + 6)? as usize;
            let seg_count = seg_count_x2 / 2;
            let end_base = sub_off + 14;
            let start_base = end_base + seg_count_x2 + 2;
            let delta_base = start_base + seg_count_x2;
            let range_base = delta_base + seg_count_x2;
            for i in 0..seg_count {
                let end_c = read_u16(self.data, end_base + i * 2)?;
                if c <= end_c {
                    let start_c = read_u16(self.data, start_base + i * 2)?;
                    if c < start_c {
                        return None;
                    }
                    let id_delta = read_i16(self.data, delta_base + i * 2)?;
                    let range_off = read_u16(self.data, range_base + i * 2)? as usize;
                    if range_off == 0 {
                        return Some((c as i32 + id_delta as i32) as u16);
                    }
                    let ptr = range_base + i * 2 + range_off + ((c - start_c) as usize) * 2;
                    let gid = read_u16(self.data, ptr)?;
                    if gid == 0 {
                        return None;
                    }
                    return Some((gid as i32 + id_delta as i32) as u16);
                }
            }
            None
        }
    }

    fn advance_width(&self, gid: u16) -> u16 {
        let idx = (gid as usize).min(self.num_hmetrics.saturating_sub(1) as usize);
        read_u16(self.data, self.hmtx_off + idx * 4).unwrap_or(self.units_per_em / 2)
    }

    fn glyph_range(&self, gid: u16) -> Option<(usize, usize)> {
        if gid >= self.num_glyphs {
            return None;
        }
        let (a, b) = if self.index_to_loc_format == 0 {
            let o1 = (read_u16(self.data, self.loca_off + (gid as usize) * 2)? as usize) * 2;
            let o2 = (read_u16(self.data, self.loca_off + (gid as usize + 1) * 2)? as usize) * 2;
            (o1, o2)
        } else {
            let o1 = read_u32(self.data, self.loca_off + (gid as usize) * 4)? as usize;
            let o2 = read_u32(self.data, self.loca_off + (gid as usize + 1) * 4)? as usize;
            (o1, o2)
        };
        if b <= a || self.glyf_off + b > self.data.len() {
            return None;
        }
        Some((self.glyf_off + a, self.glyf_off + b))
    }

    /// Emit PDF vector path commands (`m`, `l`, `c`, `h`) for a glyph with affine transform.
    fn emit_glyph_path(
        &self,
        s: &mut PdfStream,
        gid: u16,
        scale: f64,
        ox: f64,
        oy: f64,
        depth: u8,
    ) -> bool {
        if depth > 4 {
            return false;
        }
        let Some((g_start, g_end)) = self.glyph_range(gid) else {
            return false;
        };
        if g_end - g_start < 10 {
            return false;
        }
        let num_contours = read_i16(self.data, g_start).unwrap_or(0);
        if num_contours >= 0 {
            self.emit_simple_glyph(s, g_start, num_contours as usize, scale, ox, oy)
        } else {
            self.emit_compound_glyph(s, g_start + 10, scale, ox, oy, depth + 1)
        }
    }

    fn emit_simple_glyph(
        &self,
        s: &mut PdfStream,
        g_start: usize,
        num_contours: usize,
        scale: f64,
        ox: f64,
        oy: f64,
    ) -> bool {
        if num_contours == 0 {
            return false;
        }
        let mut end_pts = Vec::with_capacity(num_contours);
        let mut pos = g_start + 10;
        for _ in 0..num_contours {
            let Some(ep) = read_u16(self.data, pos) else {
                return false;
            };
            end_pts.push(ep as usize);
            pos += 2;
        }
        let num_pts = end_pts.last().copied().unwrap_or(0) + 1;
        let Some(instr_len) = read_u16(self.data, pos) else {
            return false;
        };
        pos += 2 + instr_len as usize;

        let mut flags = Vec::with_capacity(num_pts);
        while flags.len() < num_pts {
            let Some(&fl) = self.data.get(pos) else {
                return false;
            };
            pos += 1;
            flags.push(fl);
            if fl & 0x08 != 0 {
                let Some(&rep) = self.data.get(pos) else {
                    return false;
                };
                pos += 1;
                for _ in 0..rep {
                    if flags.len() < num_pts {
                        flags.push(fl);
                    }
                }
            }
        }

        let mut xs = Vec::with_capacity(num_pts);
        let mut cur_x = 0i32;
        for &fl in &flags {
            let dx = if fl & 0x02 != 0 {
                let Some(&b) = self.data.get(pos) else {
                    return false;
                };
                pos += 1;
                if fl & 0x10 != 0 { b as i32 } else { -(b as i32) }
            } else if fl & 0x10 != 0 {
                0
            } else {
                let Some(d) = read_i16(self.data, pos) else {
                    return false;
                };
                pos += 2;
                d as i32
            };
            cur_x += dx;
            xs.push(cur_x as f64);
        }

        let mut ys = Vec::with_capacity(num_pts);
        let mut cur_y = 0i32;
        for &fl in &flags {
            let dy = if fl & 0x04 != 0 {
                let Some(&b) = self.data.get(pos) else {
                    return false;
                };
                pos += 1;
                if fl & 0x20 != 0 { b as i32 } else { -(b as i32) }
            } else if fl & 0x20 != 0 {
                0
            } else {
                let Some(d) = read_i16(self.data, pos) else {
                    return false;
                };
                pos += 2;
                d as i32
            };
            cur_y += dy;
            ys.push(cur_y as f64);
        }

        let mut start = 0usize;
        let mut emitted = false;
        for &end in &end_pts {
            if end < start || end >= num_pts {
                break;
            }
            let count = end - start + 1;
            if count < 2 {
                start = end + 1;
                continue;
            }
            let pt = |i: usize| -> (f64, f64, bool) {
                let idx = start + (i % count);
                (ox + xs[idx] * scale, oy + ys[idx] * scale, flags[idx] & 0x01 != 0)
            };

            let p0 = pt(0);
            let p_last = pt(count - 1);
            let (mut cur, start_idx) = if p0.2 {
                ((p0.0, p0.1), 1usize)
            } else if p_last.2 {
                ((p_last.0, p_last.1), 0usize)
            } else {
                (((p0.0 + p_last.0) * 0.5, (p0.1 + p_last.1) * 0.5), 0usize)
            };
            let _ = writeln!(s.buf, "{:.2} {:.2} m", cur.0, cur.1);
            let first = cur;

            let mut i = start_idx;
            let mut visited = 0usize;
            while visited < count {
                let p = pt(i);
                if p.2 {
                    let _ = writeln!(s.buf, "{:.2} {:.2} l", p.0, p.1);
                    cur = (p.0, p.1);
                    i += 1;
                    visited += 1;
                } else {
                    let p_next = pt(i + 1);
                    let end_pt = if p_next.2 {
                        i += 2;
                        visited += 2;
                        (p_next.0, p_next.1)
                    } else {
                        i += 1;
                        visited += 1;
                        ((p.0 + p_next.0) * 0.5, (p.1 + p_next.1) * 0.5)
                    };
                    // Quadratic Bezier (cur, p, end_pt) -> Cubic Bezier for PDF `c`
                    let c1x = cur.0 + (2.0 / 3.0) * (p.0 - cur.0);
                    let c1y = cur.1 + (2.0 / 3.0) * (p.1 - cur.1);
                    let c2x = end_pt.0 + (2.0 / 3.0) * (p.0 - end_pt.0);
                    let c2y = end_pt.1 + (2.0 / 3.0) * (p.1 - end_pt.1);
                    let _ = writeln!(
                        s.buf,
                        "{c1x:.2} {c1y:.2} {c2x:.2} {c2y:.2} {:.2} {:.2} c",
                        end_pt.0, end_pt.1
                    );
                    cur = end_pt;
                }
            }
            let _ = (cur, first);
            s.buf.push_str("h\n");
            emitted = true;
            start = end + 1;
        }
        emitted
    }

    fn emit_compound_glyph(
        &self,
        s: &mut PdfStream,
        mut pos: usize,
        scale: f64,
        ox: f64,
        oy: f64,
        depth: u8,
    ) -> bool {
        let mut emitted = false;
        loop {
            let (Some(flags), Some(gid)) = (read_u16(self.data, pos), read_u16(self.data, pos + 2)) else {
                break;
            };
            pos += 4;
            let (dx, dy) = if flags & 0x0001 != 0 {
                let (Some(a1), Some(a2)) = (read_i16(self.data, pos), read_i16(self.data, pos + 2)) else {
                    break;
                };
                pos += 4;
                (a1 as f64, a2 as f64)
            } else {
                let (Some(&a1), Some(&a2)) = (self.data.get(pos), self.data.get(pos + 1)) else {
                    break;
                };
                pos += 2;
                (a1 as i8 as f64, a2 as i8 as f64)
            };
            if flags & 0x0008 != 0 {
                pos += 2;
            } else if flags & 0x0040 != 0 {
                pos += 4;
            } else if flags & 0x0080 != 0 {
                pos += 8;
            }
            if flags & 0x0002 != 0 {
                emitted |= self.emit_glyph_path(s, gid, scale, ox + dx * scale, oy + dy * scale, depth);
            } else {
                emitted |= self.emit_glyph_path(s, gid, scale, ox, oy, depth);
            }
            if flags & 0x0020 == 0 {
                break;
            }
        }
        emitted
    }
}

fn read_u16(d: &[u8], off: usize) -> Option<u16> {
    let b = d.get(off..off + 2)?;
    Some(u16::from_be_bytes([b[0], b[1]]))
}

fn read_i16(d: &[u8], off: usize) -> Option<i16> {
    read_u16(d, off).map(|v| v as i16)
}

fn read_u32(d: &[u8], off: usize) -> Option<u32> {
    let b = d.get(off..off + 4)?;
    Some(u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
}

/// Draw text using embedded NanumGothic vector outlines for Hangul/non-ASCII,
/// and Base-14 Helvetica for pure ASCII strings. Never panics on missing glyphs.
fn draw_hangul_text(
    s: &mut PdfStream,
    x: f64,
    y: f64,
    size_pt: f64,
    text: &str,
    mode: PdfTextMode,
) {
    if mode == PdfTextMode::Base14Ascii || text.is_ascii() {
        s.text(x, y, size_pt, "F1", text);
        return;
    }
    let Some(font) = TtfFont::parse(NANUM_GOTHIC_TTF) else {
        s.text(x, y, size_pt, "F1", &safe_label(text, "TEXT"));
        return;
    };
    let scale = size_pt / font.units_per_em as f64;
    let mut pen_x = x;
    let mut drew_any = false;
    for ch in text.chars() {
        if ch == ' ' {
            pen_x += size_pt * 0.35;
            continue;
        }
        if let Some(gid) = font.glyph_id(ch) {
            if font.emit_glyph_path(s, gid, scale, pen_x, y, 0) {
                s.buf.push_str("f\n");
                drew_any = true;
            }
            pen_x += font.advance_width(gid) as f64 * scale;
        } else {
            // Safe geometric fallback box for unsupported glyph
            let w = size_pt * 0.65;
            let _ = writeln!(s.buf, "{pen_x:.2} {y:.2} {w:.2} {:.2} re S", size_pt * 0.8);
            pen_x += w + size_pt * 0.1;
        }
    }
    if !drew_any {
        s.text(x, y, size_pt, "F1", &safe_label(text, "TEXT"));
    }
}

/// Overlay a crisp vector Hangul project & sheet header banner at top-left of a sheet.
fn draw_hangul_sheet_banner(
    s: &mut PdfStream,
    project_name: &str,
    sheet_label: &str,
    _pw: f64,
    ph: f64,
) {
    let margin = 10.0 * MM_TO_PT;
    let inner = 3.0 * MM_TO_PT;
    let bx = margin + inner + 10.0;
    let by = ph - margin - inner - 18.0;
    s.fill_rgb(0.08, 0.12, 0.20);
    draw_hangul_text(
        s,
        bx,
        by,
        10.0,
        &format!("{project_name} - {sheet_label}"),
        PdfTextMode::VectorHangulOutline,
    );
}

// ---------------------------------------------------------------------------
// Extended Sheet 1: Longitudinal / Transverse Section Sheet
// ---------------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
fn draw_section_sheet(
    s: &mut PdfStream,
    proj: &Project,
    cfg: &PdfPlotConfig,
    opts: &PdfPlotExtOptions,
    axis: SectionAxis,
    sheet_no: usize,
    total_sheets: usize,
    pw: f64,
    ph: f64,
) {
    let title = match axis {
        SectionAxis::LongitudinalX => "LONGITUDINAL SECTION (X-Z)",
        SectionAxis::TransverseY => "TRANSVERSE SECTION (Y-Z)",
    };
    let ko_title = match axis {
        SectionAxis::LongitudinalX => "종단면도 (X-Z)",
        SectionAxis::TransverseY => "횡단면도 (Y-Z)",
    };
    let (vp_l, vp_b, vp_r, vp_t) =
        draw_sheet_frame(s, cfg, title, "1:100", sheet_no, total_sheets, pw, ph);
    if opts.text_mode == PdfTextMode::VectorHangulOutline {
        draw_hangul_sheet_banner(s, &opts.project_name, ko_title, pw, ph);
    }

    let (lo, hi) = proj
        .bounds(None)
        .unwrap_or((p2(0.0, 0.0), p2(12_000.0, 8_000.0)));
    let (span_lo, span_hi) = match axis {
        SectionAxis::LongitudinalX => (lo.x as f64, hi.x as f64),
        SectionAxis::TransverseY => (lo.y as f64, hi.y as f64),
    };
    let span_w = (span_hi - span_lo).max(4000.0) + 2000.0;
    let max_z = proj
        .levels
        .iter()
        .map(|l| l.elev as f64)
        .fold(0.0_f64, f64::max)
        + 4500.0;

    let vp_w = (vp_r - vp_l - 80.0).max(100.0);
    let vp_h = (vp_t - vp_b - 60.0).max(100.0);
    let sc = (vp_w / span_w).min(vp_h / max_z);
    let ox = vp_l + 60.0;
    let oy = vp_b + 30.0;
    let map = |u: f64, z: f64| -> (f64, f64) { (ox + (u - span_lo + 1000.0) * sc, oy + z * sc) };

    // Level datum lines & slabs
    for (li, lv) in proj.levels.iter().enumerate() {
        let z = lv.elev as f64;
        let (x0, y0) = map(span_lo - 500.0, z);
        let (x1, _) = map(span_hi + 500.0, z);
        s.save();
        s.stroke_rgb(0.55, 0.58, 0.65);
        s.line_width(0.5);
        s.dash(5.0, 3.0);
        s.line(x0, y0, x1, y0);
        s.solid();
        s.restore();

        // Slab thickness bar
        s.fill_rgb(0.84, 0.86, 0.89);
        s.stroke_rgb(0.25, 0.28, 0.34);
        s.line_width(0.6);
        let slab_h = (200.0 * sc).max(2.5);
        s.rect_fill_stroke(x0, y0 - slab_h, x1 - x0, slab_h);

        s.fill_rgb(0.12, 0.14, 0.18);
        let lbl = safe_label(&lv.name, &format!("L{}", li + 1));
        s.text(vp_l + 6.0, y0 + 2.0, 6.8, "F1", &lbl);
        s.text(vp_l + 6.0, y0 - 7.5, 6.0, "F2", &format!("FL+{:.0}", lv.elev));
    }

    // Elements projected onto section plane
    for e in &proj.elements {
        let lv_z = proj.levels.get(e.level).map(|l| l.elev as f64).unwrap_or(0.0);
        let pick_u = |p: P2| -> f64 {
            match axis {
                SectionAxis::LongitudinalX => p.x as f64,
                SectionAxis::TransverseY => p.y as f64,
            }
        };
        match &e.kind {
            Kind::Wall { a, b, h, .. } => {
                let ua = pick_u(*a);
                let ub = pick_u(*b);
                let p0 = map(ua.min(ub), lv_z);
                let p1 = map(ua.max(ub), lv_z + *h as f64);
                let w = (p1.0 - p0.0).max(2.5);
                s.stroke_rgb(0.25, 0.27, 0.32);
                s.line_width(0.8);
                s.rect_stroke(p0.0, p0.1, w, (p1.1 - p0.1).max(3.0));
            }
            Kind::Duct { a, b, h, z, sys, .. } => {
                let (r, g, bl) = duct_rgb(*sys);
                let ua = pick_u(*a);
                let ub = pick_u(*b);
                let p0 = map(ua.min(ub), lv_z + *z as f64);
                let p1 = map(ua.max(ub), lv_z + *z as f64 + *h as f64);
                s.stroke_rgb(r, g, bl);
                s.line_width(1.1);
                s.rect_stroke(p0.0, p0.1, (p1.0 - p0.0).max(4.0), (p1.1 - p0.1).max(3.0));
                s.fill_rgb(r, g, bl);
                s.text(p0.0 + 2.0, p1.1 + 2.0, 5.2, "F2", &format!("{} BOP+{:.0}", duct_code(*sys), z));
            }
            Kind::Pipe { a, b, dia, z, sys } => {
                let (r, g, bl) = pipe_rgb(*sys);
                let ua = pick_u(*a);
                let ub = pick_u(*b);
                let p0 = map(ua.min(ub), lv_z + *z as f64);
                let p1 = map(ua.max(ub), lv_z + *z as f64);
                s.stroke_rgb(r, g, bl);
                s.line_width(1.2);
                s.line(p0.0, p0.1, p1.0.max(p0.0 + 3.0), p1.1);
                s.fill_rgb(r, g, bl);
                s.text(p0.0 + 2.0, p0.1 + 2.5, 5.0, "F2", &format!("{} DN{:.0} CL+{:.0}", pipe_code(*sys), dia, z));
            }
            Kind::Tray { a, b, h, z, .. } => {
                let ua = pick_u(*a);
                let ub = pick_u(*b);
                let p0 = map(ua.min(ub), lv_z + *z as f64);
                let p1 = map(ua.max(ub), lv_z + *z as f64 + *h as f64);
                s.stroke_rgb(0.45, 0.35, 0.12);
                s.line_width(0.9);
                s.rect_stroke(p0.0, p0.1, (p1.0 - p0.0).max(4.0), (p1.1 - p0.1).max(2.0));
            }
            _ => {}
        }
    }
}

// ---------------------------------------------------------------------------
// Extended Sheet 2: Mechanical Room / Core Enlarged Detail Sheet
// ---------------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
fn draw_mech_detail_sheet(
    s: &mut PdfStream,
    proj: &Project,
    cfg: &PdfPlotConfig,
    opts: &PdfPlotExtOptions,
    sheet_no: usize,
    total_sheets: usize,
    pw: f64,
    ph: f64,
) {
    let equips: Vec<&Element> = proj
        .elements
        .iter()
        .filter(|e| matches!(e.kind, Kind::Equip { .. } | Kind::Panel { .. }))
        .collect();
    let (mut min_x, mut min_y, mut max_x, mut max_y) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
    for e in &equips {
        match &e.kind {
            Kind::Equip { p, w, d, .. } | Kind::Panel { p, w, d, .. } => {
                min_x = min_x.min((p.x - w * 0.5) as f64);
                max_x = max_x.max((p.x + w * 0.5) as f64);
                min_y = min_y.min((p.y - d * 0.5) as f64);
                max_y = max_y.max((p.y + d * 0.5) as f64);
            }
            _ => {}
        }
    }
    if min_x > max_x {
        let (lo, hi) = proj
            .bounds(Some(0))
            .unwrap_or((p2(0.0, 0.0), p2(6000.0, 4000.0)));
        let cx = (lo.x + hi.x) as f64 * 0.5;
        let cy = (lo.y + hi.y) as f64 * 0.5;
        min_x = cx - 2500.0;
        max_x = cx + 2500.0;
        min_y = cy - 2000.0;
        max_y = cy + 2000.0;
    }
    let pad = 1200.0;
    let model_w = (max_x - min_x + 2.0 * pad).max(3000.0);
    let model_h = (max_y - min_y + 2.0 * pad).max(2500.0);
    let scale_label = if model_w <= 6000.0 { "1:25" } else { "1:50" };

    let (vp_l, vp_b, vp_r, vp_t) = draw_sheet_frame(
        s,
        cfg,
        "MECHANICAL ROOM / CORE DETAIL",
        scale_label,
        sheet_no,
        total_sheets,
        pw,
        ph,
    );
    if opts.text_mode == PdfTextMode::VectorHangulOutline {
        draw_hangul_sheet_banner(s, &opts.project_name, "기계실 확대 상세도", pw, ph);
    }

    let vp_w = (vp_r - vp_l - 40.0).max(100.0);
    let vp_h = (vp_t - vp_b - 40.0).max(100.0);
    let sc = (vp_w / model_w).min(vp_h / model_h);
    let cx = (min_x + max_x) * 0.5;
    let cy = (min_y + max_y) * 0.5;
    let vp_cx = (vp_l + vp_r) * 0.5;
    let vp_cy = (vp_b + vp_t) * 0.5;
    let to_pt = |p: P2| -> (f64, f64) {
        (vp_cx + (p.x as f64 - cx) * sc, vp_cy + (p.y as f64 - cy) * sc)
    };

    // Draw zoomed bounding box & clearance dimensions
    let b0 = to_pt(p2(min_x as f32, min_y as f32));
    let b1 = to_pt(p2(max_x as f32, max_y as f32));
    s.save();
    s.stroke_rgb(0.45, 0.48, 0.55);
    s.line_width(0.5);
    s.dash(4.0, 2.5);
    s.rect_stroke(b0.0, b0.1, b1.0 - b0.0, b1.1 - b0.1);
    s.solid();
    s.restore();
    s.fill_rgb(0.20, 0.24, 0.30);
    s.text(b0.0, b0.1 - 10.0, 6.2, "F2", &format!("ZONE {:.0} x {:.0} mm", max_x - min_x, max_y - min_y));

    for e in &proj.elements {
        match &e.kind {
            Kind::Equip { p, w, d, rot, et, name, .. } => {
                let pts: Vec<(f64, f64)> = rect_corners(*p, *w, *d, *rot).iter().map(|c| to_pt(*c)).collect();
                s.fill_rgb(0.90, 0.93, 0.98);
                s.stroke_rgb(0.14, 0.22, 0.42);
                s.line_width(1.3);
                s.poly_stroke(&pts, true);
                let c = to_pt(*p);
                let lbl = safe_label(name, et.prefix());
                s.fill_rgb(0.10, 0.16, 0.32);
                s.text(c.0 - 12.0, c.1 + 2.0, 6.8, "F1", &lbl);
                s.text(c.0 - 16.0, c.1 - 7.0, 5.5, "F2", &format!("{:.0}x{:.0} mm", w, d));
            }
            Kind::Panel { p, w, d, rot, name, .. } => {
                let pts: Vec<(f64, f64)> = rect_corners(*p, *w, *d, *rot).iter().map(|c| to_pt(*c)).collect();
                s.stroke_rgb(0.75, 0.45, 0.05);
                s.line_width(1.2);
                s.poly_stroke(&pts, true);
                let c = to_pt(*p);
                s.fill_rgb(0.75, 0.45, 0.05);
                s.text(c.0 - 10.0, c.1, 6.0, "F1", &safe_label(name, "PNL"));
            }
            Kind::Pipe { a, b, dia, sys, .. } => {
                let (r, g, bl) = pipe_rgb(*sys);
                let pa = to_pt(*a);
                let pb = to_pt(*b);
                s.stroke_rgb(r, g, bl);
                s.line_width(1.2);
                s.line(pa.0, pa.1, pb.0, pb.1);
                let _ = dia;
            }
            Kind::Duct { a, b, w, sys, .. } => {
                let (r, g, bl) = duct_rgb(*sys);
                let pts: Vec<(f64, f64)> = band(*a, *b, *w, 0.0, 0.0).iter().map(|c| to_pt(*c)).collect();
                s.stroke_rgb(r, g, bl);
                s.line_width(1.0);
                s.poly_stroke(&pts, true);
            }
            _ => {}
        }
    }
}

// ---------------------------------------------------------------------------
// Extended Sheet 3: Spool Isometric Fabrication Sheet
// ---------------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
fn draw_spool_iso_sheet(
    s: &mut PdfStream,
    cfg: &PdfPlotConfig,
    opts: &PdfPlotExtOptions,
    views: &[crate::fabspool::SpoolIsoView],
    spool_sheet_idx: usize,
    sheet_no: usize,
    total_sheets: usize,
    pw: f64,
    ph: f64,
) {
    let title = format!("SPOOL ISOMETRIC FABRICATION #{spool_sheet_idx:02}");
    let (vp_l, vp_b, vp_r, vp_t) =
        draw_sheet_frame(s, cfg, &title, "NTS", sheet_no, total_sheets, pw, ph);
    if opts.text_mode == PdfTextMode::VectorHangulOutline {
        draw_hangul_sheet_banner(
            s,
            &opts.project_name,
            &format!("스풀 아이소 제작도 #{spool_sheet_idx:02}"),
            pw,
            ph,
        );
    }

    let bom_h = 92.0;
    let draw_b = vp_b + bom_h + 10.0;
    let draw_h = (vp_t - draw_b).max(120.0);
    let draw_w = (vp_r - vp_l).max(200.0);

    let cols = 2usize;
    let rows = 2usize;
    let cell_w = draw_w / cols as f64;
    let cell_h = draw_h / rows as f64;

    for (idx, view) in views.iter().take(4).enumerate() {
        let col = idx % cols;
        let row = idx / cols;
        let cx0 = vp_l + col as f64 * cell_w + 6.0;
        let cy0 = vp_t - (row + 1) as f64 * cell_h + 6.0;
        let cw = cell_w - 12.0;
        let ch = cell_h - 12.0;

        s.stroke_rgb(0.65, 0.70, 0.78);
        s.line_width(0.6);
        s.rect_stroke(cx0, cy0, cw, ch);

        s.fill_rgb(0.10, 0.14, 0.22);
        s.text(
            cx0 + 6.0,
            cy0 + ch - 12.0,
            7.2,
            "F1",
            &format!("{}  [{}]", view.spool_id, view.joint_type),
        );
        s.text(
            cx0 + 6.0,
            cy0 + ch - 22.0,
            6.0,
            "F2",
            &format!("L={:.0}mm  SEGS={}", view.total_length_mm, view.segments.len()),
        );

        // Compute 2D isometric bounds for this spool
        let mut pts2: Vec<([f32; 2], [f32; 2])> = Vec::with_capacity(view.segments.len());
        let (mut min_x, mut min_y, mut max_x, mut max_y) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        for seg in &view.segments {
            let p0 = crate::fabspool::project_iso_point(seg.start_mm);
            let p1 = crate::fabspool::project_iso_point(seg.end_mm);
            min_x = min_x.min(p0[0]).min(p1[0]);
            max_x = max_x.max(p0[0]).max(p1[0]);
            min_y = min_y.min(p0[1]).min(p1[1]);
            max_y = max_y.max(p0[1]).max(p1[1]);
            pts2.push((p0, p1));
        }
        let span_x = (max_x - min_x).max(100.0) as f64;
        let span_y = (max_y - min_y).max(100.0) as f64;
        let sc = ((cw - 48.0) / span_x).min((ch - 52.0) / span_y).max(0.001);
        let mid_x = (min_x + max_x) as f64 * 0.5;
        let mid_y = (min_y + max_y) as f64 * 0.5;
        let vcx = cx0 + cw * 0.5;
        let vcy = cy0 + (ch - 22.0) * 0.5;

        for (si, (p0, p1)) in pts2.iter().enumerate() {
            let x0 = vcx + (p0[0] as f64 - mid_x) * sc;
            let y0 = vcy + (p0[1] as f64 - mid_y) * sc;
            let x1 = vcx + (p1[0] as f64 - mid_x) * sc;
            let y1 = vcy + (p1[1] as f64 - mid_y) * sc;
            s.stroke_rgb(0.12, 0.34, 0.72);
            s.line_width(2.0);
            s.line(x0, y0, x1, y1);
            s.circle_stroke(x0, y0, 2.2);
            s.circle_stroke(x1, y1, 2.2);
            if let Some(seg) = view.segments.get(si) {
                s.fill_rgb(0.12, 0.22, 0.45);
                s.text(
                    (x0 + x1) * 0.5,
                    (y0 + y1) * 0.5 + 4.0,
                    5.2,
                    "F2",
                    &format!("{} {} {:.0}mm", seg.tag, seg.size_label, seg.length_mm),
                );
            }
        }
    }

    // Bottom Cut & Fitting BOM table
    let bx = vp_l + 6.0;
    let bw = draw_w - 12.0;
    let row_h = 14.0;
    let mut y = vp_b + bom_h;
    s.fill_rgb(0.16, 0.22, 0.30);
    s.rect_fill(bx, y - row_h, bw, row_h);
    s.fill_rgb(1.0, 1.0, 1.0);
    s.text(bx + 6.0, y - 10.0, 6.8, "F1", "SPOOL ID");
    s.text(bx + bw * 0.18, y - 10.0, 6.8, "F1", "TOTAL LEN (mm)");
    s.text(bx + bw * 0.36, y - 10.0, 6.8, "F1", "SEGS");
    s.text(bx + bw * 0.46, y - 10.0, 6.8, "F1", "JOINT");
    s.text(bx + bw * 0.62, y - 10.0, 6.8, "F1", "FITTINGS");
    y -= row_h;

    for view in views.iter().take(4) {
        s.stroke_rgb(0.75, 0.78, 0.84);
        s.line_width(0.4);
        s.rect_stroke(bx, y - row_h, bw, row_h);
        s.fill_rgb(0.12, 0.14, 0.18);
        s.text(bx + 6.0, y - 10.0, 6.2, "F2", &view.spool_id);
        s.text(bx + bw * 0.18, y - 10.0, 6.2, "F2", &format!("{:.0}", view.total_length_mm));
        s.text(bx + bw * 0.36, y - 10.0, 6.2, "F2", &view.segments.len().to_string());
        s.text(bx + bw * 0.46, y - 10.0, 6.2, "F2", &view.joint_type);
        let fit_cnt = format!("{} EA", view.fittings_summary.len());
        s.text(bx + bw * 0.62, y - 10.0, 6.2, "F2", &fit_cnt);
        y -= row_h;
    }
}

// ---------------------------------------------------------------------------
// Extended Sheet 4: Electrical Single-Line Diagram (SLD) Sheet
// ---------------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
fn draw_sld_sheet(
    s: &mut PdfStream,
    cfg: &PdfPlotConfig,
    opts: &PdfPlotExtOptions,
    report: &crate::kecpanel::KecProjectReport,
    sheet_no: usize,
    total_sheets: usize,
    pw: f64,
    ph: f64,
) {
    let (vp_l, vp_b, vp_r, vp_t) =
        draw_sheet_frame(s, cfg, "ELECTRICAL SINGLE-LINE DIAGRAM (SLD)", "NTS", sheet_no, total_sheets, pw, ph);
    if opts.text_mode == PdfTextMode::VectorHangulOutline {
        draw_hangul_sheet_banner(s, &opts.project_name, "전기 단선결선도 (SLD)", pw, ph);
    }

    let vp_w = (vp_r - vp_l).max(200.0);
    let mid_x = (vp_l + vp_r) * 0.5;
    let table_h = 84.0;
    let bus_y = vp_t - 68.0;

    // Top incoming / main breaker
    let main_sel = crate::kecpanel::select_kec_breaker_with_supply(
        report.total_demand_kw * 1000.0,
        380.0,
        0.85,
        15.0,
        true,
        crate::kecpanel::KecLoadCategory::HvacMotor,
        report.supply_mode,
        0.0,
    );
    s.stroke_rgb(0.10, 0.14, 0.22);
    s.line_width(1.4);
    s.line(mid_x, vp_t - 10.0, mid_x, bus_y);
    s.fill_rgb(0.95, 0.96, 0.99);
    s.rect_fill_stroke(mid_x - 72.0, vp_t - 42.0, 144.0, 24.0);
    s.fill_rgb(0.08, 0.12, 0.20);
    s.text(
        mid_x - 66.0,
        vp_t - 28.0,
        7.0,
        "F1",
        &format!("MAIN MCCB {}AT/{}AF {}kA", main_sel.at_a, main_sel.af_a, main_sel.short_circuit_ka),
    );
    s.text(
        mid_x - 66.0,
        vp_t - 38.0,
        6.0,
        "F2",
        &format!("TOTAL {:.2}kW (DEM {:.2}kW)", report.total_connected_kw, report.total_demand_kw),
    );

    // Main horizontal busbar
    let bus_l = vp_l + 24.0;
    let bus_r = vp_r - 24.0;
    s.stroke_rgb(0.75, 0.16, 0.16);
    s.line_width(2.6);
    s.line(bus_l, bus_y, bus_r, bus_y);
    s.fill_rgb(0.75, 0.16, 0.16);
    s.text(bus_l, bus_y + 5.0, 6.2, "F1", "MAIN BUSBAR 3P4W 380/220V");

    // Panelboard columns below busbar
    let panel_count = report.panels.len().max(1);
    let col_w = (bus_r - bus_l) / panel_count as f64;
    let panel_top_y = bus_y - 34.0;
    let branch_start_y = panel_top_y - 34.0;

    if report.panels.is_empty() {
        s.fill_rgb(0.30, 0.34, 0.40);
        s.text(mid_x - 60.0, panel_top_y - 20.0, 8.0, "F1", "NO ELECTRICAL LOADS FOUND");
    } else {
        for (pi, panel) in report.panels.iter().enumerate() {
            let px = bus_l + (pi as f64 + 0.5) * col_w;
            let mb = &panel.main_breaker;

            // Feeder line from busbar to panel box
            s.stroke_rgb(0.16, 0.22, 0.32);
            s.line_width(1.2);
            s.line(px, bus_y, px, panel_top_y);
            s.fill_rgb(0.16, 0.22, 0.32);
            s.text(
                px + 4.0,
                bus_y - 16.0,
                5.4,
                "F2",
                &format!("CV {:.1}mm2 L={:.0}m ({:.2}%)", mb.cable_mm2, panel.feeder_length_m, panel.feeder_drop_pct),
            );

            // Panel box
            let pw_box = (col_w - 18.0).clamp(80.0, 170.0);
            s.fill_rgb(0.93, 0.96, 1.00);
            s.stroke_rgb(0.14, 0.26, 0.52);
            s.line_width(1.1);
            s.rect_fill_stroke(px - pw_box * 0.5, panel_top_y - 24.0, pw_box, 24.0);
            s.fill_rgb(0.08, 0.14, 0.28);
            s.text(
                px - pw_box * 0.5 + 5.0,
                panel_top_y - 10.0,
                6.8,
                "F1",
                &format!("{} ({})", safe_label(&panel.panel_tag, "LP"), safe_label(&panel.level_name, "FL")),
            );
            s.text(
                px - pw_box * 0.5 + 5.0,
                panel_top_y - 20.0,
                5.5,
                "F2",
                &format!("{} {}AT/{}AF {:.2}kW", mb.breaker_kind, mb.at_a, mb.af_a, panel.total_demand_kw),
            );

            // Branch circuits
            let max_rows = ((branch_start_y - (vp_b + table_h + 18.0)) / 24.0).floor().max(1.0) as usize;
            let trunk_bottom = branch_start_y - (panel.branches.len().min(max_rows) as f64) * 24.0 + 10.0;
            s.stroke_rgb(0.24, 0.28, 0.36);
            s.line_width(0.9);
            s.line(px - pw_box * 0.35, panel_top_y - 24.0, px - pw_box * 0.35, trunk_bottom);

            for (bi, br) in panel.branches.iter().take(max_rows).enumerate() {
                let by = branch_start_y - bi as f64 * 24.0;
                let tx = px - pw_box * 0.35;
                let sel = &br.selection;
                s.stroke_rgb(0.24, 0.28, 0.36);
                s.line_width(0.7);
                s.line(tx, by, tx + 10.0, by);
                s.circle_stroke(tx + 12.0, by, 2.0);
                let elcb_tag = sel
                    .elcb_sensitivity_ma
                    .map(|ma| format!(" {}mA", ma))
                    .unwrap_or_default();
                let status = if sel.kec_ok { "KEC OK" } else { "NG" };
                s.fill_rgb(0.12, 0.14, 0.18);
                s.text(
                    tx + 17.0,
                    by + 2.0,
                    5.4,
                    "F1",
                    &format!("C{} {}{} {}AT/{}AF", br.circuit_no, sel.breaker_kind, elcb_tag, sel.at_a, sel.af_a),
                );
                s.text(
                    tx + 17.0,
                    by - 6.0,
                    5.0,
                    "F2",
                    &format!("{:.2}kW CV{:.1} {:.2}% {}", br.connected_w / 1000.0, sel.cable_mm2, sel.voltage_drop_pct, status),
                );
            }
        }
    }

    // Bottom panelboard load summary table
    let bx = vp_l + 6.0;
    let bw = vp_w - 12.0;
    let row_h = 14.0;
    let mut y = vp_b + table_h;
    s.fill_rgb(0.16, 0.22, 0.30);
    s.rect_fill(bx, y - row_h, bw, row_h);
    s.fill_rgb(1.0, 1.0, 1.0);
    s.text(bx + 6.0, y - 10.0, 6.4, "F1", "PANEL");
    s.text(bx + bw * 0.18, y - 10.0, 6.4, "F1", "CONNECTED (kW)");
    s.text(bx + bw * 0.34, y - 10.0, 6.4, "F1", "DEMAND (kW)");
    s.text(bx + bw * 0.49, y - 10.0, 6.4, "F1", "MAIN BREAKER");
    s.text(bx + bw * 0.68, y - 10.0, 6.4, "F1", "MAX DROP (%)");
    s.text(bx + bw * 0.84, y - 10.0, 6.4, "F1", "STATUS");
    y -= row_h;

    for panel in report.panels.iter().take(4) {
        let mb = &panel.main_breaker;
        s.stroke_rgb(0.75, 0.78, 0.84);
        s.line_width(0.4);
        s.rect_stroke(bx, y - row_h, bw, row_h);
        s.fill_rgb(0.12, 0.14, 0.18);
        s.text(bx + 6.0, y - 10.0, 6.0, "F2", &safe_label(&panel.panel_tag, "LP"));
        s.text(bx + bw * 0.18, y - 10.0, 6.0, "F2", &format!("{:.2}", panel.total_connected_kw));
        s.text(bx + bw * 0.34, y - 10.0, 6.0, "F2", &format!("{:.2}", panel.total_demand_kw));
        s.text(bx + bw * 0.49, y - 10.0, 6.0, "F2", &format!("{} {}AT/{}AF", mb.breaker_kind, mb.at_a, mb.af_a));
        s.text(bx + bw * 0.68, y - 10.0, 6.0, "F2", &format!("{:.2}%", panel.max_total_drop_pct));
        s.text(bx + bw * 0.84, y - 10.0, 6.0, "F2", if panel.all_kec_ok { "KEC OK" } else { "NG" });
        y -= row_h;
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

    #[test]
    fn ext_pdf_adds_sections_mech_detail_and_spool_iso_with_hangul_outlines() {
        let proj = sample_project();
        let base_pages = count_pdf_pages(&export_project_pdf(&proj, &PdfPlotConfig::default()));
        let opts = PdfPlotExtOptions {
            project_name: "테스트 기계설비 프로젝트".to_string(),
            include_sections: true,
            include_mech_detail: true,
            include_spool_iso: true,
            include_sld: true,
            max_spool_sheets: 4,
            text_mode: PdfTextMode::VectorHangulOutline,
        };
        let bytes = export_project_pdf_ext(&proj, &opts);
        let text = String::from_utf8_lossy(&bytes);

        assert!(text.starts_with("%PDF-1.4\n"), "missing PDF 1.4 header");
        assert!(text.contains("xref\n"), "missing xref table");
        assert!(text.trim_end().ends_with("%%EOF"), "missing %%EOF footer");

        let ext_pages = count_pdf_pages(&bytes);
        assert!(ext_pages >= base_pages + 5, "expected >= {} pages, got {}", base_pages + 5, ext_pages);

        // Verify Hangul vector outlines emitted filled vector paths (m/l/h/f)
        assert!(text.contains("\nh\nf\n"), "expected vector Hangul outline fill operators");
        assert!(text.contains(r"LONGITUDINAL SECTION \(X-Z\)"));
        assert!(text.contains(r"TRANSVERSE SECTION \(Y-Z\)"));
        assert!(text.contains("MECHANICAL ROOM / CORE DETAIL"));
        assert!(text.contains("SPOOL ISOMETRIC FABRICATION #01"));
        assert!(text.contains("ELECTRICAL SINGLE-LINE DIAGRAM"));
    }

    #[test]
    fn ext_pdf_sld_sheet_preserves_pdf_integrity() {
        let mut proj = sample_project();
        proj.add(0, Kind::Light { p: p2(2000.0, 2000.0), w: 600.0, d: 600.0, z: 2700.0, rot: 0.0 });
        let without_sld = PdfPlotExtOptions {
            include_sections: false,
            include_mech_detail: false,
            include_spool_iso: false,
            include_sld: false,
            ..Default::default()
        };
        let with_sld = PdfPlotExtOptions {
            include_sld: true,
            ..without_sld.clone()
        };
        let bytes_without = export_project_pdf_ext(&proj, &without_sld);
        let bytes_with = export_project_pdf_ext(&proj, &with_sld);
        assert_eq!(count_pdf_pages(&bytes_with), count_pdf_pages(&bytes_without) + 1);
        let text = String::from_utf8_lossy(&bytes_with);
        assert!(text.starts_with("%PDF-1.4\n"));
        assert!(text.contains("xref\n"));
        assert!(text.trim_end().ends_with("%%EOF"));
        assert!(text.contains("MAIN BUSBAR 3P4W 380/220V"));
    }
}
