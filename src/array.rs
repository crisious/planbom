//! Array (배열 복사): copies of the selection in rows and columns at a spacing, the way
//! drawing programs set out lights, diffusers, sprinklers or columns on a grid.

use crate::app::App;
use crate::i18n::{is_english, t};
use crate::model::*;
use crate::theme;
use eframe::egui::{self, Color32, RichText, Stroke};

pub struct ArrayUi {
    pub open: bool,
    /// How many along x (columns) and along y (rows), the first one included
    pub nx: u32,
    pub ny: u32,
    /// Spacing (mm)
    pub dx: f32,
    pub dy: f32,
}

impl Default for ArrayUi {
    fn default() -> Self {
        ArrayUi { open: false, nx: 3, ny: 1, dx: 3000.0, dy: 3000.0 }
    }
}

/// The most copies made at once.
pub const MOST: u32 = 2500;

impl App {
    /// The box around the selection in the plan.
    fn selection_box(&self) -> Option<(P2, P2)> {
        let mut lo = p2(f32::MAX, f32::MAX);
        let mut hi = p2(f32::MIN, f32::MIN);
        for e in self.proj.elements.iter().filter(|e| self.sel.contains(&e.id)) {
            for p in self.proj.elem_points(e) {
                lo = p2(lo.x.min(p.x), lo.y.min(p.y));
                hi = p2(hi.x.max(p.x), hi.y.max(p.y));
            }
        }
        (lo.x <= hi.x).then_some((lo, hi))
    }

    pub fn open_array(&mut self) {
        let Some((lo, hi)) = self.selection_box() else {
            self.status = t("먼저 배열로 복사할 요소를 선택하세요.", "Select what to copy in an array first.").into();
            return;
        };
        if !self.array.open {
            // copies side by side to begin with, at whole 100 mm
            let step = |v: f32| ((v / 100.0).ceil() * 100.0).max(500.0);
            self.array.dx = step(hi.x - lo.x + 500.0);
            self.array.dy = step(hi.y - lo.y + 500.0);
        }
        self.array.open = true;
    }

    /// Make the copies; the selection becomes all of them.
    pub fn make_array(&mut self) {
        let (nx, ny, dx, dy) = (self.array.nx.max(1), self.array.ny.max(1), self.array.dx, self.array.dy);
        if nx * ny <= 1 || nx * ny > MOST || self.sel.is_empty() {
            return;
        }
        self.snapshot();
        let first = self.sel.clone();
        let mut all = first.clone();
        for j in 0..ny {
            for i in 0..nx {
                if i == 0 && j == 0 {
                    continue;
                }
                self.sel = first.clone();
                self.copy_selection(p2(i as f32 * dx, j as f32 * dy));
                all.extend(self.sel.iter().copied());
            }
        }
        let made = all.len() - first.len();
        self.sel = all;
        self.echo(crate::planscript::EchoSource::Gui, format!("ARRAY n={nx}x{ny} dx={dx:.0} dy={dy:.0} count={made}"));
        self.changed();
        self.dirty = true;
        self.status = if is_english() { format!("Made {} copies in {nx} × {ny}. Ctrl+Z undoes it.", nx * ny - 1) } else { format!("{nx} × {ny} 배열로 사본 {}개를 만들었습니다 (요소 {made}개). Ctrl+Z로 되돌립니다.", nx * ny - 1) };
    }

    pub fn array_window(&mut self, ctx: &egui::Context) {
        if !self.array.open {
            return;
        }
        let mut open = true;
        let mut make = false;
        let n = self.sel.len();
        egui::Window::new(t("배열 복사", "Array")).id(egui::Id::new("array_win")).open(&mut open).resizable(false).default_pos([640.0, 220.0]).show(ctx, |ui| {
            ui.label(RichText::new(t("선택한 요소를 가로·세로로 같은 간격을 두고 복사합니다. 조명·디퓨저·스프링클러·기둥을 격자로 놓을 때 씁니다.", "Copies the selection along x and y at a spacing, as for lights, diffusers, sprinklers or columns on a grid.")).color(theme::TEXT_DIM));
            ui.add_space(4.0);
            egui::Grid::new("array_grid").spacing([10.0, 6.0]).show(ui, |ui| {
                ui.label("");
                ui.label(RichText::new(t("개수", "Count")).strong());
                ui.label(RichText::new(t("간격", "Spacing")).strong());
                ui.end_row();
                ui.label(t("가로 (X)", "Along X"));
                let r = ui.add(egui::DragValue::new(&mut self.array.nx).range(1..=100).speed(0.1));
                self.marks.insert("array_nx", r.rect);
                ui.add(egui::DragValue::new(&mut self.array.dx).range(-100_000.0..=100_000.0).speed(50.0).max_decimals(0).suffix(" mm"));
                ui.end_row();
                ui.label(t("세로 (Y)", "Along Y"));
                let r = ui.add(egui::DragValue::new(&mut self.array.ny).range(1..=100).speed(0.1));
                self.marks.insert("array_ny", r.rect);
                ui.add(egui::DragValue::new(&mut self.array.dy).range(-100_000.0..=100_000.0).speed(50.0).max_decimals(0).suffix(" mm"));
                ui.end_row();
            });
            let total = self.array.nx.max(1) * self.array.ny.max(1);
            ui.add_space(2.0);
            if n == 0 {
                ui.label(RichText::new(t("평면에서 복사할 요소를 선택하세요.", "Select what to copy in the plan.")).color(Color32::from_rgb(0xC0, 0x60, 0x00)));
            } else if total > MOST {
                ui.label(RichText::new(if is_english() { format!("At most {MOST} at once.") } else { format!("한 번에 {MOST}개까지 만들 수 있습니다.") }).color(Color32::from_rgb(0xC0, 0x60, 0x00)));
            } else {
                ui.label(if is_english() { format!("{n} selected element{}, {} cop{} (shown in blue in the plan).", if n == 1 { "" } else { "s" }, total - 1, if total == 2 { "y" } else { "ies" }) } else { format!("선택한 요소 {n}개의 사본 {}개를 만듭니다 (평면에 파란 선으로 미리 보입니다).", total - 1) });
            }
            ui.horizontal(|ui| {
                let r = ui.add_enabled(n > 0 && total > 1 && total <= MOST, egui::Button::new(RichText::new(t("만들기", "Make")).strong()));
                self.marks.insert("array_make", r.rect);
                make = r.clicked();
                if ui.button(t("닫기", "Close")).clicked() {
                    self.array.open = false;
                }
            });
        });
        if make {
            self.make_array();
            self.array.open = false;
        }
        if !open {
            self.array.open = false;
        }
    }

    /// Where the copies will be, while the window is open.
    pub fn paint_array_preview(&self, painter: &egui::Painter, rect: egui::Rect) {
        if !self.array.open || self.sel.is_empty() {
            return;
        }
        let (nx, ny) = (self.array.nx.max(1), self.array.ny.max(1));
        if nx * ny > MOST {
            return;
        }
        let shapes: Vec<Vec<P2>> = self.proj.elements.iter().filter(|e| self.sel.contains(&e.id) && self.visible_in_plan(e)).take(200).map(|e| self.proj.elem_points(e)).collect();
        let stroke = Stroke::new(1.2, Color32::from_rgb(0x2E, 0x6C, 0xE0));
        let mut drawn = 0;
        for j in 0..ny {
            for i in 0..nx {
                if i == 0 && j == 0 {
                    continue;
                }
                let dv = p2(i as f32 * self.array.dx, j as f32 * self.array.dy);
                for pts in &shapes {
                    let sp: Vec<egui::Pos2> = pts.iter().map(|p| self.plan_cam.w2s(rect, *p + dv)).collect();
                    if sp.len() == 2 {
                        painter.line_segment([sp[0], sp[1]], stroke);
                    } else if sp.len() > 2 {
                        painter.add(egui::Shape::closed_line(sp, stroke));
                    }
                    drawn += 1;
                    if drawn > 20_000 {
                        return;
                    }
                }
            }
        }
    }
}
