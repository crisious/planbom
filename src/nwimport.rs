//! Bringing a Navisworks model into a project. The file is read beside the window, a dialog
//! shows what is in it and asks where it goes, and a new project gets its levels from it.

use crate::app::{App, Pane, Tab};
use crate::i18n::{is_english, t};
use crate::model::{p2, Discipline, Level, Project, P2};
use crate::nwd::{NwErr, Warn};
use crate::nwlink::{Kind, Loaded, News, NwLink, Src};
use crate::nwqty::{level_of, no_storey};
use crate::platform::{Job, Picked, Purpose};
use crate::theme;
use crate::underlay::{cad_key, display_name, thousands, unit_label, UNITS};
use eframe::egui::{self, vec2, Align2, Color32, Rect, RichText, Stroke};
use std::path::Path;
use std::sync::Arc;

// .nwf files hold no model, but whoever picks one gets told what to do
const FILTER: crate::platform::Filter = ("Navisworks NWD, NWC", &["nwd", "nwc", "nwf", "NWD", "NWC", "NWF"]);

const BAD: Color32 = Color32::from_rgb(0xB0, 0x20, 0x20);
const WARN: Color32 = Color32::from_rgb(0x9A, 0x5A, 0x00);

/// A file that is being read.
pub struct Reading {
    key: String,
    name: String,
    /// The link that gets this file in place of its old one
    relink: Option<usize>,
    job: Job<Result<Loaded, NwErr>>,
    bytes: usize,
    since: f64,
}

/// Where the model is put.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Place {
    /// Origin of the file on the origin of the project
    Origin,
    /// The middle of the model in the middle of the view (of a new project: on its origin)
    Centre,
    /// Like the model that was linked before
    Same,
}

/// The open "import NWD" dialog.
pub struct NwImport {
    pub key: String,
    pub name: String,
    pub result: Result<Arc<Loaded>, String>,
    /// As a new project, else into the open one
    pub fresh: bool,
    pub unit: usize,
    pub place: Place,
    /// Levels of the file that a new project gets
    pub levels: Vec<bool>,
    pub file_hidden: bool,
    hidden: usize,
    /// Nearly all elements are hidden in the file
    mostly_hidden: bool,
    look: Option<egui::TextureHandle>,
}

impl NwImport {
    fn unit_mm(&self, f: &Loaded) -> f64 {
        if self.unit == 0 { f.unit_mm() } else { UNITS[self.unit].0 }
    }

    /// The link this dialog stands for. `centre` is the middle of the plan, `last` the model
    /// that was linked before.
    fn link(&self, f: &Loaded, centre: P2, last: Option<&NwLink>) -> NwLink {
        let mut l = NwLink::new(&self.key, &self.name, self.unit_mm(f));
        l.file_hidden = self.file_hidden;
        let u = l.unit_mm;
        // a model in survey coordinates comes down onto the heights Revit gives its levels
        let down = (-f.info.lift * u / f.m.unit_mm.unwrap_or(1.0)).round();
        match self.place {
            Place::Origin => l.offset[2] = down,
            Place::Same => {
                if let Some(o) = last {
                    l.offset = o.offset;
                    l.rot_deg = o.rot_deg;
                }
            }
            Place::Centre => {
                let to = if self.fresh { p2(0.0, 0.0) } else { centre };
                let (lo, hi) = f.body();
                l.offset = [(to.x as f64 - (lo[0] + hi[0]) * 0.5 * u).round(), (to.y as f64 - (lo[1] + hi[1]) * 0.5 * u).round(), down];
                // without levels nothing says at what height it should be
                let ground = f.ground();
                if f.info.levels.is_empty() && (ground * u).abs() > 50_000.0 {
                    l.offset[2] = (-ground * u).round();
                }
            }
        }
        l
    }
}

/// "Revit", "AutoCAD": the program a model comes from.
pub fn made_by(f: &Loaded) -> &'static str {
    let l = f.m.loader.to_lowercase();
    let s = f.m.source.to_lowercase();
    let has = |w: &[&str], ends: &[&str]| w.iter().any(|w| l.contains(w)) || ends.iter().any(|e| s.ends_with(e));
    if f.info.revit || has(&["revit"], &[".rvt", ".rfa"]) {
        "Revit"
    } else if has(&["ldifc"], &[".ifc"]) {
        "IFC"
    } else if has(&["lddwg", "autocad", "acad"], &[".dwg", ".dxf"]) {
        "AutoCAD"
    } else if has(&["lddgn", "microstation"], &[".dgn"]) {
        "MicroStation"
    } else if has(&["skp", "sketchup"], &[".skp"]) {
        "SketchUp"
    } else if has(&["ldfbx"], &[".fbx"]) {
        "FBX"
    } else if has(&["rvm", "pdms"], &[".rvm"]) {
        "PDMS/E3D (RVM)"
    } else if has(&["solidworks"], &[".sldprt", ".sldasm"]) {
        "SolidWorks"
    } else if has(&["inventor"], &[".ipt", ".iam"]) {
        "Inventor"
    } else if has(&["step"], &[".stp", ".step"]) {
        "STEP"
    } else if has(&["rhino"], &[".3dm"]) {
        "Rhino"
    } else {
        // a plant model and the steel of it, put together
        let from = |s: Src| f.info.items.iter().any(|it| it.src == s);
        match (from(Src::Plant), from(Src::Ifc)) {
            (true, true) => "E3D/PDMS · IFC",
            (true, false) => "E3D/PDMS",
            (false, true) => "IFC",
            _ => "",
        }
    }
}

/// What could not be read, in plain words.
pub fn warnings(f: &Loaded) -> Vec<String> {
    let en = is_english();
    f.m.warns
        .iter()
        .map(|w| match w {
            Warn::Tree(_) if en => "Part of the model tree could not be read.".into(),
            Warn::Tree(_) => "모델 트리의 일부를 읽지 못했습니다.".into(),
            Warn::Frags(_) if en => "Not all parts could be placed: something may be missing.".into(),
            Warn::Frags(_) => "일부 형상의 위치를 읽지 못해 빠진 부분이 있을 수 있습니다.".into(),
            Warn::Records(n) if en => format!("{n} shapes of an unknown kind are left out."),
            Warn::Records(n) => format!("알 수 없는 종류의 형상 {n}개는 빠졌습니다."),
            Warn::Clouds(n) if en => format!("{n} point clouds are left out."),
            Warn::Clouds(n) => format!("점군(포인트 클라우드) {n}개는 빠졌습니다."),
            Warn::Texts(n) if en => format!("{n} texts in 3D are left out."),
            Warn::Texts(n) => format!("3D 문자 {n}개는 빠졌습니다."),
            Warn::Units if en => "The files in this model were made in different units: please check the real size.".into(),
            Warn::Units => "모아 놓은 파일들의 단위가 서로 다릅니다. 실제 크기를 확인하세요.".into(),
        })
        .collect()
}

/// The files a coordination model was put together from; empty for a model of one file.
pub fn files_in(f: &Loaded) -> Vec<String> {
    let s = &f.m.sources;
    let names: Vec<String> = s
        .iter()
        .filter(|a| !s.iter().any(|b| b.node > a.node && b.node < f.m.nodes[a.node as usize].end))
        .map(|a| match f.m.name(a.node) {
            "" => display_name(&a.path),
            n => n.to_string(),
        })
        .collect();
    if names.len() > 1 { names } else { vec![] }
}

/// "72.5 × 55.6 × 19.9 m": the building, without strays far away from it
pub fn size_of(f: &Loaded, mm: f64) -> String {
    let (lo, hi) = f.body();
    let v = [0, 1, 2].map(|k| (hi[k] - lo[k]) * mm / 1000.0);
    let d = if v.iter().fold(0.0f64, |a, b| a.max(*b)) < 3.0 { 3 } else { 1 };
    format!("{:.d$} × {:.d$} × {:.d$} m", v[0], v[1], v[2])
}

/// How many elements stand on each level of the file.
fn on_levels(f: &Loaded) -> Vec<usize> {
    let ids: Vec<Option<u32>> = f.info.levels.iter().map(|l| f.m.book.find(&l.0)).collect();
    let mut n = vec![0; ids.len()];
    for it in f.info.items.iter().filter(|i| i.level != 0) {
        if let Some(k) = ids.iter().position(|i| *i == Some(it.level)) {
            n[k] += 1;
        }
    }
    n
}

/// Which levels of a file make storeys. Files have levels for ceilings, footings and parapets
/// too; of those that lie close together it is the one most things stand on.
fn storeys(levels: &[(String, f64)], used: &[usize]) -> Vec<bool> {
    let mut out = vec![false; levels.len()];
    let mut last: Option<usize> = None;
    let mut i = 0;
    while i < levels.len() {
        let z = levels[i].1;
        let near = (i..levels.len()).take_while(|k| levels[*k].1 < z + 2000.0);
        let b = near.filter(|k| !no_storey(&levels[*k].0)).max_by_key(|k| (used[*k], usize::MAX - *k));
        let Some(b) = b else {
            i += 1;
            continue;
        };
        match last {
            Some(l) if levels[b].1 - levels[l].1 < 1999.0 => {
                if used[b] > used[l] * 3 {
                    out[l] = false;
                    out[b] = true;
                    last = Some(b);
                }
            }
            _ => {
                out[b] = true;
                last = Some(b);
            }
        }
        i = b + 1;
    }
    if last.is_none() && !out.is_empty() {
        out[0] = true;
    }
    out
}

/// An empty project with those levels of a model that are `on`.
pub fn project_from(name: &str, f: &Loaded, link: &NwLink, on: &[bool]) -> Project {
    let k = link.unit_mm / f.m.unit_mm.unwrap_or(1.0);
    let levels: Vec<(String, f64)> = f.info.levels.iter().zip(on).filter(|(_, on)| **on).map(|(l, _)| (l.0.clone(), l.1 * k + link.offset[2])).collect();
    project_for(name, &levels, f.ground() * link.unit_mm + link.offset[2])
}

fn project_for(name: &str, levels: &[(String, f64)], lowest: f64) -> Project {
    let mut p = Project::blank();
    p.name = Path::new(name).file_stem().map(|s| s.to_string_lossy().to_string()).filter(|s| !s.is_empty()).unwrap_or(p.name);
    let tidy = |z: f64| ((z * 10.0).round() / 10.0 + 0.0) as f32;
    p.levels = levels.iter().map(|(n, z)| Level { name: n.clone(), elev: tidy(*z), height: 4000.0 }).collect();
    if p.levels.is_empty() {
        // the file has none: one at the ground, or at the foot of the model
        let z = if (-2500.0..2500.0).contains(&lowest) { 0.0 } else { (lowest / 10.0).round() * 10.0 };
        p.levels.push(Level { name: t("1층", "Level 1").into(), elev: z as f32, height: 4000.0 });
    }
    for i in 1..p.levels.len() {
        p.levels[i - 1].height = p.levels[i].elev - p.levels[i - 1].elev;
    }
    p.make_default_views();
    p
}

impl App {
    /// Insert > NWD: pick a Navisworks model.
    pub fn link_nwd(&mut self) {
        if let Some(r) = crate::platform::pick(Purpose::Nwd, t("Navisworks 모델(NWD) 가져오기", "Import Navisworks model (NWD)"), FILTER) {
            self.file_opened(r);
        }
    }

    /// Pick the file of linked model `i` again (moved file, or a new browser session).
    pub fn pick_nwd_again(&mut self, i: usize) {
        if let Some(r) = crate::platform::pick(Purpose::NwdRelink(i), t("NWD 파일 다시 선택", "Pick the NWD file again"), FILTER) {
            self.file_opened(r);
        }
    }

    pub fn import_nwd_path(&mut self, path: &Path) {
        match std::fs::read(path) {
            Ok(b) => self.import_nwd_bytes(&display_name(&path.to_string_lossy()), Some(path), b),
            Err(e) => self.status = format!("{} {}", t("파일을 열 수 없습니다:", "Could not open the file:"), e),
        }
    }

    /// Read a picked model; the dialog opens when that is done.
    pub fn import_nwd_bytes(&mut self, name: &str, path: Option<&Path>, bytes: Vec<u8>) {
        self.nwin.agreed = false;
        self.read_nwd(name, cad_key(name, path), bytes, None);
    }

    /// The file of linked model `i` was picked again.
    pub fn relink_nwd(&mut self, i: usize, name: &str, path: Option<&Path>, bytes: Vec<u8>) {
        if i < self.proj.nwlinks.len() {
            self.read_nwd(name, cad_key(name, path), bytes, Some(i));
        }
    }

    fn read_nwd(&mut self, name: &str, key: String, bytes: Vec<u8>, relink: Option<usize>) {
        self.nwin.dialog = None;
        let n = bytes.len();
        self.nwin.reading = Some(Reading { key, name: display_name(name), relink, bytes: n, since: crate::platform::millis(), job: Job::new(move || Loaded::read(&bytes)) });
    }

    /// See whether the file is read (once per frame).
    fn nwd_poll(&mut self, ctx: &egui::Context) {
        let Some(r) = &mut self.nwin.reading else { return };
        let Some(out) = r.job.poll() else {
            ctx.request_repaint_after(std::time::Duration::from_millis(40));
            // small files are there at once: no flicker
            if !crate::platform::WEB && crate::platform::millis() - r.since < 250.0 {
                return;
            }
            egui::Area::new(egui::Id::new("nwd_reading")).order(egui::Order::Foreground).anchor(Align2::CENTER_CENTER, vec2(0.0, -40.0)).show(ctx, |ui| {
                egui::Frame::popup(ui.style()).inner_margin(16.0).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.add(egui::Spinner::new().size(22.0));
                        ui.vertical(|ui| {
                            ui.label(RichText::new(t("NWD 모델을 읽고 있습니다...", "Reading the NWD model...")).strong());
                            ui.label(RichText::new(format!("{} · {:.1} MB", r.name, r.bytes as f64 / 1e6)).color(theme::TEXT_DIM));
                        });
                    });
                });
            });
            return;
        };
        let Some(r) = self.nwin.reading.take() else { return };
        let result = match out {
            Some(Ok(l)) => Ok(Arc::new(l)),
            Some(Err(e)) => Err(e.text(!is_english())),
            None => Err(crate::nwlink::stopped().to_string()),
        };
        match (r.relink, result) {
            (None, result) => self.nwd_dialog(r.key, r.name, result),
            (Some(i), Ok(f)) if i < self.proj.nwlinks.len() => {
                let old = self.proj.nwlinks[i].path.clone();
                if old != r.key && !self.proj.nwlinks.iter().enumerate().any(|(k, l)| k != i && l.path == old) {
                    self.nw.forget(&old);
                }
                self.nw.put(&r.key, f);
                // the name stays: quantities and elements made from the model refer to it
                self.proj.nwlinks[i].path = r.key;
                self.dirty = true;
                self.nw_prepare();
                let (n, gone) = self.nwin.renewed.take().unwrap_or_default();
                self.status = format!("{} {}{}", t("NWD 모델을 다시 불러왔습니다:", "Reloaded the NWD model:"), r.name, renewed_text(n, gone));
            }
            (Some(_), Ok(_)) => {}
            (Some(_), Err(e)) => self.status = e,
        }
    }

    /// Open the dialog about a file that was read.
    fn nwd_dialog(&mut self, key: String, name: String, result: Result<Arc<Loaded>, String>) {
        // nothing of one's own is open: start a project from the model
        let idle = self.nwin.agreed || !self.dirty && self.file.is_none() && self.proj.nwlinks.is_empty();
        let mut d = NwImport { key, name, result, fresh: idle || self.proj.elements.is_empty() && self.proj.nwlinks.is_empty() && self.proj.underlays.is_empty(), unit: 0, place: Place::Origin, levels: vec![], file_hidden: true, hidden: 0, mostly_hidden: false, look: None };
        if let Ok(f) = &d.result {
            let u = f.unit_mm();
            let (lo, hi) = f.body();
            let far = (0..2).any(|k| ((lo[k] + hi[k]) * 0.5 * u).abs() > 1.0e6);
            d.place = if !d.fresh && !self.proj.nwlinks.is_empty() {
                Place::Same
            } else if far {
                Place::Centre
            } else {
                Place::Origin
            };
            d.levels = storeys(&f.info.levels, &on_levels(f));
            let hidden = f.hidden_in_file();
            d.hidden = hidden.len();
            // a file saved with nearly everything hidden would come in looking empty
            let off: usize = hidden.iter().map(|n| f.items_in(*n).len()).sum();
            d.mostly_hidden = off > 0 && off * 20 >= f.info.items.len() * 19;
            d.file_hidden = !d.mostly_hidden;
        }
        self.nwin.dialog = Some(d);
    }

    /// A name no other link has: elements and quantities refer to it.
    fn nwd_free_name(&self, name: &str) -> String {
        let used = |n: &str| self.proj.nwlinks.iter().any(|l| l.name == n);
        if !used(name) {
            return name.to_string();
        }
        (2..).map(|k| format!("{name} ({k})")).find(|n| !used(n)).unwrap_or_default()
    }

    /// Put the model of the open dialog into a project.
    pub fn confirm_nwd_import(&mut self) {
        let Some(d) = self.nwin.dialog.take() else { return };
        let Ok(f) = d.result.clone() else { return };
        if d.fresh && !std::mem::take(&mut self.nwin.agreed) && !self.confirm_discard() {
            self.nwin.dialog = Some(d);
            return;
        }
        let link = d.link(&f, self.plan_cam.center, self.proj.nwlinks.last());
        if d.fresh {
            self.replace_project(project_from(&d.name, &f, &link, &d.levels), None);
        }
        self.put_nwd(link, f, d.fresh);
    }

    /// Open a model that comes with the program as a project of its own.
    pub fn open_nwd_example(&mut self, name: &str, title: &str) -> bool {
        let Some(f) = crate::examples::builtin(name).and_then(|b| Loaded::read(&b).ok()).map(Arc::new) else { return false };
        let link = NwLink::new(&format!("{}{name}", crate::underlay::BUILTIN), name, f.unit_mm());
        let on = storeys(&f.info.levels, &on_levels(&f));
        self.replace_project(project_from(title, &f, &link, &on), None);
        self.put_nwd(link, f, true);
        // nothing of one's own is in there yet
        self.dirty = false;
        true
    }

    /// Add a link to a file that was read, and look at it.
    fn put_nwd(&mut self, mut link: NwLink, f: Arc<Loaded>, fresh: bool) {
        link.name = self.nwd_free_name(&link.name);
        let name = link.name.clone();
        self.nw.put(&link.path, f.clone());
        self.proj.nwlinks.push(link);
        self.dirty = true;
        self.nw_prepare();
        self.nwd_show(self.proj.nwlinks.len() - 1, fresh);
        // the buttons for what comes next are here
        self.tab = Tab::Insert;
        let n = thousands(f.info.items.len());
        self.status = if is_english() {
            format!("Imported {name}: {n} elements. Click one to see its properties; 'Quantities' under Navisworks on the Insert tab puts them into the BOM.")
        } else {
            format!("NWD 모델을 가져왔습니다: {name} (부재 {n}개). 부재를 누르면 속성이 보이고, 삽입 탭의 'NWD 물량'에서 BOM에 넣습니다.")
        };
    }

    /// Look at a linked model in both views.
    pub fn nwd_show(&mut self, i: usize, fresh: bool) {
        let Some(s) = self.nw.scene(i).cloned() else { return };
        let mut n = vec![0usize; self.proj.levels.len()];
        // how much of the model the current plan leaves out
        let (mut all, mut out) = (0, 0);
        for (k, it) in s.file.info.items.iter().enumerate() {
            if matches!(it.kind, Kind::Site | Kind::Room | Kind::Helper) || !s.shows(k) {
                continue;
            }
            n[level_of(&self.proj.levels, &s, k)] += 1;
            all += 1;
            out += crate::nwview::plan_cat(it.kind).is_some_and(|c| !self.view().shows(c)) as usize;
        }
        let most = n.iter().copied().max().unwrap_or(0);
        let now = self.level();
        let mut order: Vec<usize> = (0..n.len()).collect();
        order.sort_by(|a, b| self.proj.levels[*a].elev.total_cmp(&self.proj.levels[*b].elev));
        // stay on this level when the model has something there
        let level = if !fresh && n.get(now).is_some_and(|k| *k > 0) { now } else { order.into_iter().find(|k| n[*k] * 3 >= most).unwrap_or(now) };
        if fresh || level != now || out * 2 > all {
            let views = &self.proj.views;
            let disc = self.view().disc;
            let same = views.iter().position(|v| v.level == level && !v.ceiling && v.disc == disc).filter(|_| !fresh && out * 2 <= all);
            if let Some(v) = same.or_else(|| views.iter().position(|v| v.level == level && v.disc == Discipline::Coord)).or_else(|| views.iter().position(|v| v.level == level && !v.ceiling)) {
                self.cur_view = v;
                if self.view().disc == Discipline::Coord {
                    for k in ["coord", "coord/main", "coord/main/plans"] {
                        self.browser_open.insert(k.into(), true);
                    }
                }
            }
        }
        self.all_levels_3d = true;
        self.view3d_name = t("{3D} - 모든 레벨", "{3D} - All Levels").into();
        self.first_fit = [false, false];
        self.plan_cam_init = false;
        self.cam3d_init = false;
        self.maximized = None;
        self.active_pane = Pane::Plan;
    }

    /// What `nw_prepare` was told by the scenes: quantities may have to follow.
    pub fn nwd_news(&mut self, news: Vec<News>) {
        for n in news {
            match n {
                News::Built(i) => {
                    // elements were built or taken back: they are counted in one place only
                    self.nw_qty_renew(i);
                }
                News::Read(i) => {
                    let (other, gone) = self.nw_qty_renew(i);
                    if other + gone > 0 {
                        let name = self.proj.nwlinks.get(i).map(|l| l.name.clone()).unwrap_or_default();
                        self.status = format!("{name}:{}", renewed_text(other, gone));
                    }
                    self.nwin.renewed = Some((other, gone));
                }
            }
        }
    }

    pub fn nwd_import_windows(&mut self, ctx: &egui::Context) {
        self.nwd_poll(ctx);
        self.nwd_import_window(ctx);
        if self.nw.busy() {
            // the models of a project that was just opened
            ctx.request_repaint_after(std::time::Duration::from_millis(60));
        }
    }

    fn nwd_import_window(&mut self, ctx: &egui::Context) {
        let (centre, last) = (self.plan_cam.center, self.proj.nwlinks.last().cloned());
        let here = self.proj.name.clone();
        let Some(d) = self.nwin.dialog.as_mut() else { return };
        let (mut open, mut ok, mut count, mut cancel) = (true, false, false, false);
        let mut marks: Vec<(&'static str, Rect)> = vec![];
        let result = d.result.clone();
        let at = ctx.screen_rect().center() - vec2(300.0, 270.0);
        egui::Window::new(t("NWD 모델 가져오기", "Import NWD model")).id(egui::Id::new("nwd_import")).open(&mut open).collapsible(false).resizable(false).default_pos(at.max(egui::pos2(12.0, 60.0))).show(ctx, |ui| {
            let f = match &result {
                Err(e) => {
                    ui.set_max_width(420.0);
                    ui.label(RichText::new(&d.name).strong());
                    ui.add_space(4.0);
                    ui.label(RichText::new(e).color(BAD));
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        let r = ui.add(egui::Button::new(t("닫기", "Close")).min_size(vec2(84.0, 24.0)));
                        marks.push(("nwd_close", r.rect));
                        cancel = r.clicked();
                    });
                    return;
                }
                Ok(f) => f,
            };
            let mm = d.unit_mm(f);
            ui.horizontal_top(|ui| {
                // a small picture says more than numbers: is it the right file?
                let size = vec2(216.0, 162.0);
                let tex = d.look.get_or_insert_with(|| {
                    let k = ui.ctx().pixels_per_point().clamp(1.0, 3.0);
                    ui.ctx().load_texture("nwd_look", crate::nwview::portrait(f, (size.x * k) as usize, (size.y * k) as usize), egui::TextureOptions::LINEAR)
                });
                let (r, _) = ui.allocate_exact_size(size, egui::Sense::hover());
                ui.painter().rect(r, 2.0, Color32::WHITE, Stroke::new(1.0, theme::GRID_LINE), egui::StrokeKind::Outside);
                ui.painter().image(tex.id(), r, Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), Color32::WHITE);
                ui.add_space(6.0);
                ui.vertical(|ui| {
                    ui.set_width(340.0);
                    ui.label(RichText::new(&d.name).strong());
                    let by = made_by(f);
                    let mut s = if by.is_empty() { String::new() } else { format!("{by} · ") };
                    s += &format!("{} {} · {} {}", t("부재", "elements"), thousands(f.info.items.len()), t("삼각형", "triangles"), thousands(f.m.triangle_count()));
                    ui.label(RichText::new(s).color(theme::TEXT_DIM));
                    let mut kinds: Vec<(Kind, usize)> = f.info.kinds.iter().filter(|k| !matches!(k.0, Kind::Helper | Kind::Room)).map(|(k, n)| (*k, *n)).collect();
                    kinds.sort_by_key(|k| std::cmp::Reverse(k.1));
                    let more = kinds.len().saturating_sub(8);
                    let mut s = kinds.iter().take(8).map(|(k, n)| format!("{} {}", k.name(), thousands(*n))).collect::<Vec<_>>().join(" · ");
                    if more > 0 {
                        s += &if is_english() { format!(" · {more} more kinds") } else { format!(" 외 {more}종") };
                    }
                    ui.label(s);
                    let files = files_in(f);
                    if !files.is_empty() {
                        let mut s = if is_english() { format!("{} files: ", files.len()) } else { format!("모은 파일 {}개: ", files.len()) };
                        s += &files.iter().take(5).cloned().collect::<Vec<_>>().join(" · ");
                        if files.len() > 5 {
                            s += " …";
                        }
                        ui.label(RichText::new(s).color(theme::TEXT_DIM)).on_hover_text(files.join("\n"));
                    }
                    for w in warnings(f) {
                        ui.label(RichText::new(w).color(WARN));
                    }
                    let twins = f.twin_count();
                    if twins > 0 {
                        let s = if is_english() {
                            format!("{} elements are in the model twice at the same place: the quantities count them once.", thousands(twins))
                        } else {
                            format!("같은 자리에 같은 부재가 한 번 더 들어 있는 것이 {}개 있습니다. 물량에서는 한 번만 셉니다.", thousands(twins))
                        };
                        ui.label(RichText::new(s).color(WARN));
                    }
                });
            });
            ui.add_space(6.0);
            egui::Grid::new("nwd_import_grid").num_columns(2).spacing([12.0, 7.0]).show(ui, |ui| {
                ui.label(t("넣을 곳", "Goes into"));
                ui.vertical(|ui| {
                    let a = ui.radio_value(&mut d.fresh, true, t("이 모델로 새 프로젝트 시작", "A new project made from this model"));
                    let b = ui.radio_value(&mut d.fresh, false, format!("{} '{}'", t("지금 열린 프로젝트에 링크:", "The open project:"), here));
                    marks.push(("nwd_fresh", a.rect));
                    marks.push(("nwd_here", b.rect));
                    if (a.changed() || b.changed()) && d.fresh && d.place == Place::Same {
                        d.place = Place::Origin;
                    }
                });
                ui.end_row();

                ui.label(t("파일 단위", "File units"));
                ui.horizontal(|ui| {
                    let auto = format!("{} ({}: {})", t("자동", "Auto"), if f.m.unit_mm.is_some() { t("파일", "file") } else { t("추정", "guess") }, unit_label(f.unit_mm()));
                    let label = |i: usize| if i == 0 { auto.clone() } else { (if is_english() { UNITS[i].2 } else { UNITS[i].1 }).to_string() };
                    egui::ComboBox::from_id_salt("nwd_unit").selected_text(label(d.unit)).width(170.0).show_ui(ui, |ui| {
                        for i in 0..UNITS.len() {
                            ui.selectable_value(&mut d.unit, i, label(i));
                        }
                    });
                    ui.label(t("실제 크기", "Real size"));
                    ui.label(RichText::new(size_of(f, mm)).strong()).on_hover_text(t("건물 크기와 다르면 단위를 바꾸세요. 링크한 뒤에도 바꿀 수 있습니다.", "Change the units if this is not the size of the building. This also works after linking."));
                });
                ui.end_row();
                if f.m.unit_mm.is_none() {
                    ui.label("");
                    ui.label(RichText::new(t("파일에 단위가 적혀 있지 않아 크기로 추정했습니다. 실제 크기를 확인하세요.", "The file does not name its unit; this one is a guess from the size. Please check the real size.")).color(WARN));
                    ui.end_row();
                }

                ui.label(t("위치", "Position"));
                ui.vertical(|ui| {
                    if !d.fresh && last.is_some() {
                        ui.radio_value(&mut d.place, Place::Same, t("먼저 링크한 NWD 모델과 같은 위치", "Same place as the NWD model linked before"));
                    }
                    ui.radio_value(&mut d.place, Place::Origin, t("파일 원점 = 프로젝트 원점", "Origin of the file on the project's origin"));
                    ui.radio_value(&mut d.place, Place::Centre, if d.fresh { t("모델 가운데 = 프로젝트 원점", "Middle of the model on the project's origin") } else { t("모델 가운데 = 지금 평면의 가운데", "Middle of the model in the middle of the plan") });
                });
                ui.end_row();

                ui.label(t("레벨", "Levels"));
                if !d.fresh {
                    ui.label(RichText::new(t("지금 프로젝트의 레벨을 그대로 씁니다.", "The project keeps its own levels.")).color(theme::TEXT_DIM));
                } else if f.info.levels.is_empty() {
                    ui.label(RichText::new(t("파일에 레벨이 없어 1층만 만듭니다. 나중에 '레벨'에서 더할 수 있습니다.", "The file has none, so the project gets one. Add more later under Levels.")).color(theme::TEXT_DIM));
                } else {
                    let k = mm / f.m.unit_mm.unwrap_or(1.0);
                    let used = on_levels(f);
                    // the heights the project gets
                    let up = d.link(f, centre, last.as_ref()).offset[2];
                    egui::ScrollArea::vertical().id_salt("nwd_levels").max_height(118.0).show(ui, |ui| ui.vertical(|ui| {
                        for (i, (n, z)) in f.info.levels.iter().enumerate() {
                            ui.horizontal(|ui| {
                                ui.checkbox(&mut d.levels[i], n);
                                ui.label(RichText::new(format!("{:+.2} m · {} {}", (z * k + up) / 1000.0 + 0.0, t("부재", "elements"), thousands(used[i]))).color(theme::TEXT_DIM));
                            });
                        }
                    }));
                }
                ui.end_row();

                if d.hidden > 0 {
                    ui.label(t("표시", "Display"));
                    ui.vertical(|ui| {
                        ui.checkbox(&mut d.file_hidden, t("Navisworks에서 숨겨 둔 부재는 여기서도 숨기기", "Keep hidden what was hidden in Navisworks"));
                        if d.mostly_hidden {
                            ui.label(RichText::new(t("거의 모든 부재가 Navisworks에서 숨겨진 채 저장되어, 모두 보이게 가져옵니다.", "Nearly everything was hidden when the file was saved, so all of it is shown.")).small().color(WARN));
                        }
                    });
                    ui.end_row();
                }
            });
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                let r = ui.add(egui::Button::new(RichText::new(t("가져오기", "Import")).strong().color(Color32::WHITE)).fill(theme::FILE_TAB).min_size(vec2(96.0, 26.0)));
                marks.push(("nwd_ok", r.rect));
                ok = r.clicked() || ui.input(|i| i.key_pressed(egui::Key::Enter));
                let r = ui.add(egui::Button::new(t("가져와서 물량 보기", "Import and count")).min_size(vec2(130.0, 26.0))).on_hover_text(t("모델을 넣고 부재별 물량표를 바로 엽니다", "Puts the model in and opens the list of its quantities"));
                marks.push(("nwd_ok_count", r.rect));
                count = r.clicked();
                let r = ui.add(egui::Button::new(t("취소", "Cancel")).min_size(vec2(84.0, 26.0)));
                marks.push(("nwd_cancel", r.rect));
                cancel = r.clicked();
            });
            if is_centred(d, f, centre, last.as_ref()) {
                ui.label(RichText::new(t("원점에서 아주 먼 모델이라 가운데로 옮겨 놓습니다.", "The model lies very far from its origin, so it is moved to the middle.")).small().color(theme::TEXT_DIM));
            }
            if f.info.lift != 0.0 && d.place != Place::Same {
                let m = f.info.lift * mm / f.m.unit_mm.unwrap_or(1.0) / 1000.0;
                let s = if is_english() {
                    format!("Its shapes lie {:.2} m {} the heights Revit gives its levels (survey coordinates): the model is put onto its levels.", m.abs(), if m > 0.0 { "above" } else { "below" })
                } else {
                    format!("형상이 Revit 레벨 높이보다 {:.2} m {} 있어(측량 좌표로 내보낸 모델) 레벨에 맞춰 옮겨 놓습니다.", m.abs(), if m > 0.0 { "위에" } else { "아래에" })
                };
                ui.label(RichText::new(s).small().color(theme::TEXT_DIM));
            }
        });
        for (k, r) in marks {
            self.marks.insert(k, r);
        }
        if ok || count {
            self.confirm_nwd_import();
            if count && self.nwin.dialog.is_none() {
                self.open_nwd(1);
            }
        } else if cancel || !open {
            self.nwin.dialog = None;
        }
    }

    /// Files dropped onto the window: models, drawings and projects.
    pub fn take_drops(&mut self, ctx: &egui::Context) {
        let (over, dropped) = ctx.input(|i| (!i.raw.hovered_files.is_empty(), i.raw.dropped_files.clone()));
        if over {
            let p = ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::new("drop_here")));
            let r = ctx.screen_rect();
            p.rect_filled(r, 0.0, Color32::from_black_alpha(110));
            p.text(r.center(), Align2::CENTER_CENTER, t("여기에 놓으세요 (NWD, DWG, DXF, IFC, BCF, 프로젝트)", "Drop it here (NWD, DWG, DXF, IFC, BCF or project)"), theme::bold_font(20.0), Color32::WHITE);
        }
        let Some(f) = dropped.into_iter().next() else { return };
        let name = f.path.as_ref().map(|p| display_name(&p.to_string_lossy())).unwrap_or(f.name.clone());
        let ext = name.rsplit('.').next().unwrap_or("").to_lowercase();
        let purpose = match ext.as_str() {
            "nwd" | "nwc" | "nwf" => Purpose::Nwd,
            "dwg" | "dxf" => Purpose::Cad,
            "pbom" => Purpose::Project,
            // stage 5 O10: BCF issues are listed; an IFC opens as the project
            "bcfzip" | "bcf" => Purpose::Bcf,
            "ifc" => Purpose::Ifc,
            _ => {
                self.status = format!("{} {name}", t("가져올 수 없는 파일입니다:", "This kind of file can't be imported:"));
                return;
            }
        };
        if matches!(purpose, Purpose::Project | Purpose::Ifc) && !self.confirm_discard() {
            return;
        }
        let bytes = match (&f.bytes, &f.path) {
            (Some(b), _) => Ok(b.to_vec()),
            (None, Some(p)) => std::fs::read(p).map_err(|e| e.to_string()),
            _ => return,
        };
        self.start.open = false;
        self.file_opened(bytes.map(|bytes| Picked { purpose, name, path: f.path.clone(), bytes }));
    }
}

/// Is the dialog about to move a model that lies far away?
fn is_centred(d: &NwImport, f: &Loaded, centre: P2, last: Option<&NwLink>) -> bool {
    d.place == Place::Centre && {
        let l = d.link(f, centre, last);
        l.offset[0].abs().max(l.offset[1].abs()) > 1.0e6
    }
}

/// " 물량 3건이 바뀌었습니다."
fn renewed_text(other: usize, gone: usize) -> String {
    let mut s = String::new();
    if other > 0 {
        s += &if is_english() { format!(" {other} quantities in the BOM changed.") } else { format!(" BOM 물량 {other}건을 새 모델에 맞췄습니다.") };
    }
    if gone > 0 {
        s += &if is_english() { format!(" {gone} are no longer in the model and were taken out.") } else { format!(" 모델에 더 이상 없는 {gone}건은 뺐습니다.") };
    }
    s
}

/// State of reading and importing.
#[derive(Default)]
pub struct NwIn {
    pub reading: Option<Reading>,
    pub dialog: Option<NwImport>,
    /// What changed in the BOM when a file was read again
    renewed: Option<(usize, usize)>,
    /// The person agreed already to close the open project (the model came through "Open")
    pub agreed: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pick(l: &[(&str, f64, usize)]) -> Vec<String> {
        let levels: Vec<(String, f64)> = l.iter().map(|x| (x.0.to_string(), x.1)).collect();
        let used: Vec<usize> = l.iter().map(|x| x.2).collect();
        storeys(&levels, &used).iter().zip(&levels).filter(|x| *x.0).map(|x| x.1 .0.clone()).collect()
    }

    #[test]
    fn storeys_are_told_from_ceilings_and_footings() {
        assert_eq!(pick(&[("1F", 0.0, 10), ("1F Ceiling", 2700.0, 30), ("2F", 4000.0, 9), ("RF", 8000.0, 1)]), ["1F", "2F", "RF"]);
        assert_eq!(pick(&[("Foundation", -800.0, 20), ("Living Rm.", -550.0, 4), ("Level 1", 0.0, 90), ("Level 2", 3000.0, 40)]), ["Level 1", "Level 2"]);
        assert_eq!(pick(&[("T.O. Footing", -3048.0, 80), ("Level 1", 0.0, 5), ("Level 2", 5486.4, 0), ("Roof", 9000.0, 0), ("Parapet", 9600.0, 2)]), ["Level 1", "Level 2", "Roof"]);
        // a mezzanine close above a floor that hardly anything stands on
        assert_eq!(pick(&[("A", 0.0, 2), ("B", 1990.0, 1), ("C", 2100.0, 50)]), ["A", "C"]);
        assert_eq!(pick(&[("천장", 2700.0, 0)]), ["천장"]);
        assert!(pick(&[]).is_empty());
    }

    #[test]
    fn a_new_project_has_the_levels_of_the_model() {
        let p = project_for("병원 기계.nwd", &[("1F".into(), 0.04), ("2F".into(), 4200.0), ("3F".into(), 7999.999_999)], 0.0);
        assert_eq!(p.name, "병원 기계");
        assert_eq!(p.levels.iter().map(|l| (l.elev, l.height)).collect::<Vec<_>>(), [(0.0, 4200.0), (4200.0, 3800.0), (8000.0, 4000.0)]);
        assert!(p.views.iter().any(|v| v.level == 2 && v.disc == Discipline::Coord));
        assert_eq!(project_for("a", &[], -300.0).levels[0].elev, 0.0);
        assert_eq!(project_for("a", &[], 35_004.0).levels[0].elev, 35_000.0);
    }
}
