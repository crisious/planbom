//! Colours, fonts and widget style.

use eframe::egui::{self, Color32, FontFamily, FontId};
use std::sync::Arc;

pub const TITLE_BG: Color32 = Color32::from_rgb(0x1F, 0x1F, 0x1F);
pub const TITLE_BG2: Color32 = Color32::from_rgb(0x34, 0x34, 0x34);
pub const TITLE_TEXT: Color32 = Color32::from_rgb(0xD8, 0xD8, 0xD8);
pub const TAB_ROW_BG: Color32 = Color32::from_rgb(0x3E, 0x3E, 0x40);
pub const TAB_TEXT: Color32 = Color32::from_rgb(0xF0, 0xF0, 0xF0);
pub const FILE_TAB: Color32 = Color32::from_rgb(0x1E, 0x5E, 0xB0);
pub const CONTEXT_TAB: Color32 = Color32::from_rgb(0x2E, 0x8B, 0x3A);
pub const RIBBON_BG: Color32 = Color32::from_rgb(0xF3, 0xF3, 0xF2);
pub const RIBBON_LABEL_BG: Color32 = Color32::from_rgb(0xE4, 0xE7, 0xEB);
pub const RIBBON_LABEL_TEXT: Color32 = Color32::from_rgb(0x44, 0x48, 0x50);
pub const RIBBON_SEP: Color32 = Color32::from_rgb(0xCC, 0xD1, 0xD8);
pub const OPTIONS_BG: Color32 = Color32::from_rgb(0xDD, 0xE1, 0xE6);
pub const BTN_HOVER: Color32 = Color32::from_rgb(0xE3, 0xEF, 0xFB);
pub const BTN_HOVER_STROKE: Color32 = Color32::from_rgb(0xA6, 0xCC, 0xF2);
pub const BTN_ACTIVE: Color32 = Color32::from_rgb(0xC9, 0xE0, 0xF7);
pub const BTN_ACTIVE_STROKE: Color32 = Color32::from_rgb(0x5E, 0x9C, 0xDE);
pub const TEXT: Color32 = Color32::from_rgb(0x1E, 0x1E, 0x1E);
pub const TEXT_DIM: Color32 = Color32::from_rgb(0x8A, 0x8A, 0x8A);
pub const PANEL_HEADER: Color32 = Color32::from_rgb(0xCC, 0xD8, 0xE6);
pub const PANEL_HEADER_STROKE: Color32 = Color32::from_rgb(0xAE, 0xBC, 0xCE);
pub const PANEL_BG: Color32 = Color32::from_rgb(0xFF, 0xFF, 0xFF);
pub const DOCK_BG: Color32 = Color32::from_rgb(0xA9, 0xB3, 0xBD);
pub const GROUP_ROW: Color32 = Color32::from_rgb(0xE6, 0xE8, 0xEB);
pub const GRID_LINE: Color32 = Color32::from_rgb(0xD5, 0xD8, 0xDC);
pub const MDI_BG: Color32 = Color32::from_rgb(0x97, 0xA2, 0xAC);
pub const VIEW_TITLE_ACTIVE: Color32 = Color32::from_rgb(0xB6, 0xC9, 0xDE);
pub const VIEW_TITLE_ACTIVE2: Color32 = Color32::from_rgb(0xD2, 0xDE, 0xEB);
pub const VIEW_TITLE_INACTIVE: Color32 = Color32::from_rgb(0xD0, 0xD7, 0xDF);
pub const VIEW_BORDER: Color32 = Color32::from_rgb(0x8E, 0xA2, 0xBC);
pub const STATUS_BG: Color32 = Color32::from_rgb(0xDF, 0xE0, 0xE3);
pub const SEL: Color32 = Color32::from_rgb(0x00, 0x7A, 0xF0);
pub const HOVER: Color32 = Color32::from_rgb(0x3C, 0x9C, 0xFF);
pub const TEMP_DIM: Color32 = Color32::from_rgb(0x10, 0x5C, 0xD0);
pub const SNAP: Color32 = Color32::from_rgb(0x00, 0x60, 0xE0);

pub fn bold() -> FontFamily {
    FontFamily::Name("bold".into())
}

pub fn font(size: f32) -> FontId {
    FontId::new(size, FontFamily::Proportional)
}

pub fn bold_font(size: f32) -> FontId {
    FontId::new(size, bold())
}

fn read_first(paths: &[&str]) -> Option<Vec<u8>> {
    for p in paths {
        if let Ok(bytes) = std::fs::read(p) {
            if bytes.len() > 1000 {
                return Some(bytes);
            }
        }
    }
    None
}

/// Load system fonts (Segoe UI + a Korean font). Returns true when Korean glyphs are available.
pub fn setup_fonts(ctx: &egui::Context) -> bool {
    let mut fonts = egui::FontDefinitions::default();
    let windir = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into());
    let f = |n: &str| format!("{}\\Fonts\\{}", windir, n);
    let ui_regular = [f("segoeui.ttf")];
    let ui_bold = [f("segoeuib.ttf")];
    let ko_regular = [
        f("malgun.ttf"),
        "/System/Library/Fonts/AppleSDGothicNeo.ttc".to_string(),
        "/usr/share/fonts/truetype/nanum/NanumGothic.ttf".to_string(),
        "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc".to_string(),
        "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc".to_string(),
    ];
    let ko_bold = [
        f("malgunbd.ttf"),
        "/usr/share/fonts/truetype/nanum/NanumGothicBold.ttf".to_string(),
        "/usr/share/fonts/opentype/noto/NotoSansCJK-Bold.ttc".to_string(),
    ];
    let as_refs = |v: &[String]| -> Option<Vec<u8>> {
        let r: Vec<&str> = v.iter().map(|s| s.as_str()).collect();
        read_first(&r)
    };

    let mut regular_chain: Vec<String> = vec![];
    let mut bold_chain: Vec<String> = vec![];
    // A web page can't read the computer's fonts: it carries Nanum Gothic (SIL OFL).
    #[cfg(target_arch = "wasm32")]
    let (ko_regular, ko_bold, ui_regular, ui_bold): ([String; 0], [String; 0], [String; 0], [String; 0]) = {
        let _ = (ko_regular, ko_bold, ui_regular, ui_bold);
        fonts.font_data.insert("ko".into(), Arc::new(egui::FontData::from_static(include_bytes!("../assets/fonts/NanumGothic-Regular.ttf"))));
        fonts.font_data.insert("ko_b".into(), Arc::new(egui::FontData::from_static(include_bytes!("../assets/fonts/NanumGothic-Bold.ttf"))));
        regular_chain.push("ko".into());
        bold_chain.push("ko_b".into());
        ([], [], [], [])
    };
    #[cfg(target_arch = "wasm32")]
    let mut korean = true;
    if let Some(b) = as_refs(&ui_regular) {
        fonts.font_data.insert("ui".into(), Arc::new(egui::FontData::from_owned(b)));
        regular_chain.push("ui".into());
    }
    #[cfg(not(target_arch = "wasm32"))]
    let mut korean = false;
    if let Some(b) = as_refs(&ko_regular) {
        fonts.font_data.insert("ko".into(), Arc::new(egui::FontData::from_owned(b)));
        regular_chain.push("ko".into());
        korean = true;
    }
    if let Some(b) = as_refs(&ui_bold) {
        fonts.font_data.insert("ui_b".into(), Arc::new(egui::FontData::from_owned(b)));
        bold_chain.push("ui_b".into());
    }
    if let Some(b) = as_refs(&ko_bold) {
        fonts.font_data.insert("ko_b".into(), Arc::new(egui::FontData::from_owned(b)));
        bold_chain.push("ko_b".into());
    } else if korean {
        bold_chain.push("ko".into());
    }

    let prop = fonts.families.entry(FontFamily::Proportional).or_default();
    for (i, n) in regular_chain.iter().enumerate() {
        prop.insert(i, n.clone());
    }
    let defaults = prop.clone();
    let mono = fonts.families.entry(FontFamily::Monospace).or_default();
    if korean {
        mono.push("ko".into());
    }
    let mut b = bold_chain.clone();
    for n in defaults {
        if !b.contains(&n) {
            b.push(n);
        }
    }
    fonts.families.insert(bold(), b);
    ctx.set_fonts(fonts);
    korean
}

pub fn apply_style(ctx: &egui::Context) {
    let mut visuals = egui::Visuals::light();
    visuals.panel_fill = Color32::from_rgb(0xF0, 0xF2, 0xF5);
    visuals.window_fill = Color32::from_rgb(0xFA, 0xFB, 0xFC);
    visuals.extreme_bg_color = Color32::WHITE;
    visuals.faint_bg_color = Color32::from_rgb(0xF3, 0xF5, 0xF8);
    visuals.selection.bg_fill = Color32::from_rgb(0xC5, 0xDE, 0xF8);
    visuals.selection.stroke = egui::Stroke::new(1.0, Color32::from_rgb(0x1E, 0x5E, 0xB0));
    visuals.hyperlink_color = Color32::from_rgb(0x1E, 0x5E, 0xB0);
    visuals.window_corner_radius = egui::CornerRadius::same(3);
    visuals.menu_corner_radius = egui::CornerRadius::same(2);
    visuals.window_shadow = egui::epaint::Shadow { offset: [2, 4], blur: 10, spread: 0, color: Color32::from_black_alpha(50) };
    visuals.popup_shadow = egui::epaint::Shadow { offset: [2, 3], blur: 6, spread: 0, color: Color32::from_black_alpha(40) };
    for w in [
        &mut visuals.widgets.noninteractive,
        &mut visuals.widgets.inactive,
        &mut visuals.widgets.hovered,
        &mut visuals.widgets.active,
        &mut visuals.widgets.open,
    ] {
        w.corner_radius = egui::CornerRadius::same(2);
    }
    visuals.widgets.inactive.bg_fill = Color32::from_rgb(0xF4, 0xF5, 0xF7);
    visuals.widgets.inactive.weak_bg_fill = Color32::from_rgb(0xF4, 0xF5, 0xF7);
    visuals.widgets.inactive.bg_stroke = egui::Stroke::new(1.0, Color32::from_rgb(0xBC, 0xC3, 0xCC));
    visuals.widgets.hovered.bg_fill = BTN_HOVER;
    visuals.widgets.hovered.weak_bg_fill = BTN_HOVER;
    visuals.widgets.hovered.bg_stroke = egui::Stroke::new(1.0, BTN_HOVER_STROKE);
    visuals.widgets.active.bg_fill = BTN_ACTIVE;
    visuals.widgets.active.weak_bg_fill = BTN_ACTIVE;
    visuals.widgets.active.bg_stroke = egui::Stroke::new(1.0, BTN_ACTIVE_STROKE);
    visuals.widgets.noninteractive.fg_stroke = egui::Stroke::new(1.0, TEXT);
    visuals.widgets.inactive.fg_stroke = egui::Stroke::new(1.0, TEXT);
    visuals.widgets.noninteractive.bg_stroke = egui::Stroke::new(1.0, Color32::from_rgb(0xC8, 0xCE, 0xD6));
    ctx.set_visuals(visuals);

    ctx.style_mut(|s| {
        use egui::TextStyle;
        s.text_styles.insert(TextStyle::Body, font(12.5));
        s.text_styles.insert(TextStyle::Button, font(12.5));
        s.text_styles.insert(TextStyle::Small, font(10.5));
        s.text_styles.insert(TextStyle::Heading, bold_font(15.0));
        s.text_styles.insert(TextStyle::Monospace, FontId::new(12.0, FontFamily::Monospace));
        s.spacing.item_spacing = egui::vec2(6.0, 3.0);
        s.spacing.button_padding = egui::vec2(6.0, 2.0);
        s.spacing.interact_size = egui::vec2(36.0, 20.0);
        s.spacing.combo_height = 300.0;
        s.interaction.tooltip_delay = 0.35;
    });
}

/// Mix two colours (k = 0 -> a, k = 1 -> b).
pub fn mix(a: Color32, b: Color32, k: f32) -> Color32 {
    let k = k.clamp(0.0, 1.0);
    let l = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * k).round() as u8;
    Color32::from_rgba_unmultiplied(l(a.r(), b.r()), l(a.g(), b.g()), l(a.b(), b.b()), l(a.a(), b.a()))
}

/// Washed-out "halftone" version of a colour.
pub fn halftone(c: Color32) -> Color32 {
    mix(c, Color32::WHITE, 0.55)
}

/// A small triangle pointing down, for lists that open. Drawn, because the fonts lack the sign.
pub fn down_mark(p: &egui::Painter, c: egui::Pos2, r: f32, col: Color32) {
    use egui::vec2;
    p.add(egui::Shape::convex_polygon(vec![c + vec2(-r, -r * 0.5), c + vec2(r, -r * 0.5), c + vec2(0.0, r * 0.65)], col, egui::Stroke::NONE));
}

/// The corner with an arrow that stands beside some panel titles of the ribbon.
pub fn corner_mark(p: &egui::Painter, c: egui::Pos2, r: f32, col: Color32) {
    use egui::vec2;
    let s = egui::Stroke::new(1.0, col);
    p.line_segment([c + vec2(-r, -r), c + vec2(r * 0.3, -r)], s);
    p.line_segment([c + vec2(-r, -r), c + vec2(-r, r * 0.3)], s);
    p.line_segment([c + vec2(-r * 0.2, -r * 0.2), c + vec2(r, r)], s);
    p.line_segment([c + vec2(r, r), c + vec2(r, r * 0.1)], s);
    p.line_segment([c + vec2(r, r), c + vec2(r * 0.1, r)], s);
}

/// The number of a step, in a filled circle.
pub fn step_mark(ui: &mut egui::Ui, n: &str) {
    let (r, _) = ui.allocate_exact_size(egui::vec2(18.0, 18.0), egui::Sense::hover());
    ui.painter().circle_filled(r.center(), 8.5, FILE_TAB);
    ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, n, bold_font(11.5), Color32::WHITE);
}

pub fn scale(c: Color32, k: f32) -> Color32 {
    let f = |x: u8| ((x as f32) * k).round().clamp(0.0, 255.0) as u8;
    Color32::from_rgb(f(c.r()), f(c.g()), f(c.b()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    /// Characters outside ASCII and Hangul in the string literals of a source file.
    fn special(src: &str) -> Vec<char> {
        let src = src.split("#[cfg(test)]\nmod tests").next().unwrap_or(src);
        let mut out = vec![];
        let c: Vec<char> = src.chars().collect();
        let mut i = 0;
        while i < c.len() {
            if c[i] == '/' && c.get(i + 1) == Some(&'/') {
                while i < c.len() && c[i] != '\n' {
                    i += 1;
                }
            } else if c[i] == '\'' && (c.get(i + 2) == Some(&'\'') || c.get(i + 1) == Some(&'\\')) {
                // a character
                i += if c[i + 1] == '\\' { 3 } else { 2 };
            } else if c[i] == '"' {
                i += 1;
                while i < c.len() && c[i] != '"' {
                    if c[i] == '\\' {
                        i += 1;
                    } else if !c[i].is_ascii() && !('가'..='힣').contains(&c[i]) {
                        out.push(c[i]);
                    }
                    i += 1;
                }
            }
            i += 1;
        }
        out
    }

    /// Every sign the program writes has to be in the fonts, or a box is shown instead:
    /// Windows (Segoe UI, Malgun Gothic) and the web page (Nanum Gothic).
    #[test]
    fn every_sign_in_the_interface_can_be_drawn() {
        // read from what people type or from drawings, never shown
        let input = "φΦ⌀øØ✕′’″”，．－–—\u{FEFF}";
        let mut used: BTreeMap<char, Vec<String>> = BTreeMap::new();
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        for e in std::fs::read_dir(&root).unwrap().filter_map(|e| e.ok()) {
            let name = e.file_name().to_string_lossy().to_string();
            if !name.ends_with(".rs") || name.starts_with("demo") {
                continue;
            }
            for ch in special(&std::fs::read_to_string(e.path()).unwrap().replace("\r\n", "\n")) {
                let v = used.entry(ch).or_default();
                if !input.contains(ch) && !v.contains(&name) {
                    v.push(name.clone());
                }
            }
        }
        used.retain(|_, v| !v.is_empty());
        assert!(used.len() > 10, "{used:?}");

        let desktop = egui::Context::default();
        let windows = setup_fonts(&desktop);
        let web = egui::Context::default();
        let mut f = egui::FontDefinitions::default();
        f.font_data.insert("ko".into(), Arc::new(egui::FontData::from_static(include_bytes!("../assets/fonts/NanumGothic-Regular.ttf"))));
        f.families.entry(FontFamily::Proportional).or_default().insert(0, "ko".into());
        web.set_fonts(f);
        let mut missing = vec![];
        for (name, ctx, on) in [("desktop", &desktop, windows), ("web", &web, true)] {
            if !on {
                continue;
            }
            let _ = ctx.run(egui::RawInput::default(), |_| {});
            for (ch, files) in &used {
                if !ctx.fonts(|f| f.has_glyph(&font(12.0), *ch)) {
                    missing.push(format!("{ch} U+{:04X} ({name}: {})", *ch as u32, files.join(", ")));
                }
            }
        }
        assert!(missing.is_empty(), "no picture for: {missing:#?}\nall: {:?}", used.keys().collect::<String>());
    }
}
