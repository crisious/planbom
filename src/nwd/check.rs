//! Figures of real files, for comparing this reader with another one. Not part of the program.
//! NWD_FILES names the files (one per line, "name|path").

use super::*;

fn dump(name: &str, m: &NwModel) -> String {
    let unit = match m.unit_mm {
        None => "Unknown".to_string(),
        Some(v) => ["Meters", "Centimeters", "Millimeters", "Feet", "Inches", "Yards"].iter().enumerate().find(|(i, _)| unit_of_code(*i as i32) == Some(v)).map(|(_, n)| n.to_string()).unwrap_or(format!("{v}")),
    };
    let len = |i: u32| m.book.s(i).encode_utf16().count();
    let (mut hidden, mut tabs, mut props, mut names, mut keys) = (0, 0, 0, 0, 0);
    let mut elems = std::collections::HashSet::new();
    for (i, n) in m.nodes.iter().enumerate() {
        hidden += n.hidden() as usize;
        if n.elem > 0 {
            elems.insert(n.elem);
        }
        if i > 0 {
            names += len(n.name);
        }
        for t in m.node_tabs(i as u32) {
            tabs += 1;
            for p in m.book.tab_props(*t) {
                props += 1;
                keys += len(m.book.key_pair(p.key).0);
            }
        }
    }
    let (mut tri, mut seg, mut vert, mut points) = (0, 0, 0, 0);
    let (mut sum, mut area) = ([0f64; 3], 0f64);
    let (mut lo, mut hi) = ([f64::MAX; 3], [f64::MIN; 3]);
    let mut rgba = [0f64; 4];
    for f in &m.frags {
        let r = &m.geos.recs[f.rec as usize];
        let p = &m.poses[f.pose as usize];
        tri += r.tri_count();
        seg += r.seg_count();
        if r.kind == RecKind::Point {
            points += r.vn;
        }
        let w: Vec<[f64; 3]> = m.geos.verts(r).iter().map(|v| p.apply(*v)).collect();
        vert += w.len();
        for v in &w {
            for k in 0..3 {
                sum[k] += v[k];
                lo[k] = lo[k].min(v[k]);
                hi[k] = hi[k].max(v[k]);
            }
        }
        if r.kind == RecKind::Tri {
            for t in m.geos.index(r).chunks_exact(3) {
                let [a, b, c] = [w[t[0] as usize], w[t[1] as usize], w[t[2] as usize]];
                let (u, v) = ([b[0] - a[0], b[1] - a[1], b[2] - a[2]], [c[0] - a[0], c[1] - a[1], c[2] - a[2]]);
                let x = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
                area += (x[0] * x[0] + x[1] * x[1] + x[2] * x[2]).sqrt() / 2.0;
            }
        }
        for k in 0..4 {
            rgba[k] += f.rgba[k] as f64 / 255.0;
        }
    }
    let mut s = format!("FILE {name}\nversion {} unit {unit} loader {}\n", m.version, m.loader);
    s += &format!("nodes {} hidden {hidden} elements {} tabs {tabs} props {props} letters {names} {keys}\n", m.nodes.len(), elems.len());
    s += &format!("meshes {} vertices {vert} triangles {tri} segments {seg} points {points}\n", m.frags.len());
    if vert > 0 {
        let n = vert as f64;
        s += &format!("box {:.2} {:.2} {:.2} {:.2} {:.2} {:.2}\n", lo[0], lo[1], lo[2], hi[0], hi[1], hi[2]);
        s += &format!("mean {:.3} {:.3} {:.3} area {area:.2}\n", sum[0] / n, sum[1] / n, sum[2] / n);
    }
    s += &format!("colour {:.1} {:.1} {:.1} {:.1}\n", rgba[0], rgba[1], rgba[2], rgba[3]);
    s + &format!("notes {:?} source {:?} parts {:?}\n", m.warns, m.source, m.sources.iter().map(|s| (&s.loader, s.unit)).collect::<Vec<_>>())
}

/// The files named in the list file NWD_FILES points to (`name|path` per line). Not set:
/// none, the tests pass without files. Set: the list must be readable, name at least one
/// file and every file must open, or the test fails and says why (4C W4c: a list given as
/// its contents instead of its path opened nothing and 32 tests passed). Prints how many
/// files were opened either way.
pub(super) fn read_nwd_list() -> Vec<(String, String)> {
    match nwd_list_from(std::env::var_os("NWD_FILES").map(|v| v.to_string_lossy().into_owned())) {
        Ok(files) => {
            println!("NWD_FILES: {} files opened", files.len());
            files
        }
        Err(why) => panic!("NWD_FILES: {why}"),
    }
}

fn nwd_list_from(var: Option<String>) -> Result<Vec<(String, String)>, String> {
    let Some(list) = var else { return Ok(vec![]) };
    let text = std::fs::read_to_string(&list).map_err(|e| format!("the list {list:?} cannot be read ({e}); NWD_FILES is the path of a file with one name|path per line, not the list itself"))?;
    let files: Vec<(String, String)> = text
        .strip_prefix('\u{feff}')
        .unwrap_or(&text)
        .lines()
        .filter_map(|line| line.split_once('|').map(|(a, b)| (a.to_string(), b.trim().to_string())))
        .collect();
    if files.is_empty() {
        return Err(format!("the list {list:?} names no file (one name|path per line)"));
    }
    let bad: Vec<String> = files.iter().filter_map(|(n, p)| std::fs::File::open(p).err().map(|e| format!("{n} ({p}): {e}"))).collect();
    if !bad.is_empty() {
        return Err(format!("{} of {} files cannot be opened: {}", bad.len(), files.len(), bad.join("; ")));
    }
    Ok(files)
}

/// A listed file's bytes; a file that opened in [`read_nwd_list`] but cannot be read fails.
pub(super) fn read_file(path: &str) -> Vec<u8> {
    std::fs::read(path).unwrap_or_else(|e| panic!("NWD_FILES: {path} cannot be read: {e}"))
}

#[test]
fn nwd_list_fails_loudly_when_given() {
    let dir = std::env::temp_dir().join(format!("planbom_nwd_list_test_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("a.nwd");
    std::fs::write(&file, b"x").unwrap();
    let list = |name: &str, text: &str| {
        let p = dir.join(name);
        std::fs::write(&p, text).unwrap();
        p.to_string_lossy().into_owned()
    };
    let good = list("good.txt", &format!("a.nwd|{}\n", file.display()));
    let empty = list("empty.txt", "\n");
    let missing = list("missing.txt", &format!("a.nwd|{}\nb.nwd|{}\n", file.display(), dir.join("b.nwd").display()));
    assert_eq!(nwd_list_from(None), Ok(vec![]));
    assert_eq!(nwd_list_from(Some(good)).map(|v| v.len()), Ok(1));
    // the contents of the list instead of its path
    let e = nwd_list_from(Some(format!("a.nwd|{}", file.display()))).unwrap_err();
    assert!(e.contains("cannot be read") && e.contains("not the list itself"), "{e}");
    let e = nwd_list_from(Some(empty)).unwrap_err();
    assert!(e.contains("names no file"), "{e}");
    let e = nwd_list_from(Some(missing)).unwrap_err();
    assert!(e.contains("1 of 2 files cannot be opened") && e.contains("b.nwd"), "{e}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn read_nwd_list_strips_utf8_bom() {
    let tmp = std::env::temp_dir().join(format!("planbom_nwd_bom_test_{}.txt", std::process::id()));
    std::fs::write(&tmp, "\u{feff}first.nwd|C:\\a\\first.nwd\nsecond.nwd|C:\\b\\second.nwd\n").unwrap();
    let text = std::fs::read_to_string(&tmp).unwrap();
    let _ = std::fs::remove_file(&tmp);
    let parsed: Vec<(&str, &str)> = text
        .strip_prefix('\u{feff}')
        .unwrap_or(&text)
        .lines()
        .filter_map(|line| line.split_once('|'))
        .collect();
    assert_eq!(parsed, vec![("first.nwd", "C:\\a\\first.nwd"), ("second.nwd", "C:\\b\\second.nwd")]);
}

#[test]
#[ignore = "needs NWD_FILES"]
fn figures_of_real_files() {
    for (name, path) in read_nwd_list() {
        let d = read_file(&path);
        let t = std::time::Instant::now();
        match load(&d) {
            Ok(m) => {
                let ms = t.elapsed().as_millis();
                print!("{}time {ms} ms, {} KB file\n---\n", dump(&name, &m), d.len() / 1024);
            }
            Err(e) => print!("FILE {name}\nerror {e:?}: {}\n---\n", e.text(true)),
        }
    }
}

/// How the trees of real files are built: chains of kinds from the top down to the geometry.
#[test]
#[ignore = "needs NWD_FILES"]
fn structure_of_real_files() {
    for (name, path) in read_nwd_list() {
        let m = load(&read_file(&path)).unwrap_or_else(|e| panic!("NWD_FILES: {path} cannot be loaded: {e:?} {}", e.text(true)));
        println!("FILE {name}: {} loader {} source {}", m.nodes.len(), m.loader, m.source);
        let mut seen: std::collections::BTreeMap<String, (usize, String)> = Default::default();
        for f in &m.frags {
            let (mut kinds, mut names) = (vec![], vec![]);
            let mut n = f.node;
            while n != NONE && n != 0 {
                let x = &m.nodes[n as usize];
                let tabs: Vec<&str> = m.node_tabs(n).iter().map(|t| m.book.s(m.book.tabs[*t as usize].internal)).collect();
                let el = if tabs.contains(&"LcRevitData_Element") { "+E" } else if tabs.contains(&"LcOaPropOverrideCat") { "+o" } else { "" };
                kinds.push(format!("{}{}{el}:{:x}", x.tag, m.book.internal(x.kind), x.flags));
                names.push(m.name(n).chars().take(28).collect::<String>());
                n = x.parent;
            }
            kinds.reverse();
            names.reverse();
            let e = seen.entry(kinds.join(" > ")).or_insert((0, names.join(" > ")));
            e.0 += 1;
        }
        let mut v: Vec<_> = seen.into_iter().collect();
        v.sort_by_key(|x| std::cmp::Reverse(x.1 .0));
        for (k, (n, ex)) in v.iter().take(12) {
            println!("  {n:6} {k}\n         {ex}");
        }
    }
}

/// Which properties the elements of each Revit category have.
#[test]
#[ignore = "needs NWD_FILES"]
fn properties_of_real_files() {
    // category, tab, key → (count, shown, kind, examples)
    let mut all: std::collections::BTreeMap<(String, String, String), (usize, String, String, Vec<String>)> = Default::default();
    let mut cats: std::collections::BTreeMap<String, usize> = Default::default();
    for (_, path) in read_nwd_list() {
        let m = load(&read_file(&path)).unwrap_or_else(|e| panic!("NWD_FILES: {path} cannot be loaded: {e:?} {}", e.text(true)));
        for (i, n) in m.nodes.iter().enumerate() {
            let tabs = m.node_tabs(i as u32);
            let is = |t: &u32| m.book.s(m.book.tabs[*t as usize].internal) == "LcRevitData_Element";
            if !tabs.iter().any(is) || n.parent == NONE || m.node_tabs(n.parent).iter().any(is) {
                continue;
            }
            let mut up = i as u32;
            while m.nodes[up as usize].depth > 2 {
                up = m.nodes[up as usize].parent;
            }
            let cat = m.name(up).to_string();
            *cats.entry(cat.clone()).or_default() += 1;
            for t in tabs {
                for p in m.book.tab_props(*t) {
                    let (kind, v) = match p.v {
                        PV::Str(s) => ("text", m.book.s(s).chars().take(24).collect()),
                        PV::Len(v) => ("length", format!("{v:.3}")),
                        PV::Area(v) => ("area", format!("{v:.2}")),
                        PV::Vol(v) => ("volume", format!("{v:.2}")),
                        PV::Num(v) => ("number", format!("{v:.3}")),
                        PV::Angle(v) => ("angle", format!("{v:.3}")),
                        PV::Int(v) => ("int", v.to_string()),
                        PV::Bool(v) => ("yes/no", v.to_string()),
                        PV::Time(v) => ("time", v.to_string()),
                        PV::None => ("-", String::new()),
                    };
                    let k = (cat.clone(), m.book.s(m.book.tabs[*t as usize].internal).to_string(), m.book.internal(p.key).to_string());
                    let e = all.entry(k).or_insert((0, m.book.shown(p.key).to_string(), kind.to_string(), vec![]));
                    e.0 += 1;
                    if e.3.len() < 3 && !v.is_empty() && !e.3.contains(&v) {
                        e.3.push(v);
                    }
                }
            }
        }
    }
    for (c, n) in &cats {
        println!("CATEGORY {c}: {n}");
        for ((_, tab, key), (k, shown, kind, ex)) in all.range((c.clone(), String::new(), String::new())..).take_while(|x| &x.0 .0 == c) {
            println!("   {k:5} {tab} {key} [{shown}] {kind} {}", ex.join(" | "));
        }
    }
}

/// Damaged files must end in a message, never in a crash.
#[test]
#[ignore = "needs NWD_FILES"]
fn damaged_files_do_not_crash() {
    let mut seed = 0x2545_F491_4F6C_DD1Du64;
    let mut rnd = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    let (mut ok, mut err) = (0, 0);
    for (_, path) in read_nwd_list() {
        let d = read_file(&path);
        if d.len() > 1_500_000 {
            continue;
        }
        // cut off, and with wrong bytes; what is read is also sorted into elements and placed
        let read = |d: &[u8]| crate::nwlink::Loaded::read(d).map(|f| f.body()).is_ok();
        for k in 1..6 {
            let n = d.len() * k / 6;
            if read(&d[..n]) { ok += 1 } else { err += 1 }
        }
        for _ in 0..12 {
            let mut e = d.clone();
            for _ in 0..1 + rnd() % 6 {
                let i = (rnd() % e.len() as u64) as usize;
                e[i] = rnd() as u8;
            }
            if read(&e) { ok += 1 } else { err += 1 }
        }
        // wrong bytes inside the unpacked pieces reach further than those in the packed file
        let Ok(c) = container::open(&d) else { continue };
        let mut book = Book::new();
        let get = |n: &str| c.entry(&[n]).and_then(|e| c.single(e)).unwrap_or_default();
        let (tree, frags) = (get("LcOpNwdLogicalHierarchy"), get("LcOpNwdFragments"));
        let roots = c.entry(&["LcOaPartitionProps"]).map(|e| c.streams(e)).unwrap_or_default();
        for _ in 0..40 {
            let (mut t, mut f, mut p) = (tree.clone(), frags.clone(), roots.clone());
            for v in [&mut t, &mut f].into_iter().chain(p.iter_mut()) {
                if v.len() > 8 {
                    let i = (rnd() % v.len() as u64) as usize;
                    v[i] = rnd() as u8;
                }
            }
            let r = super::tree::read(&mut book, &t, &p, 0);
            let (n, _) = r.expand();
            for (i, x) in n.iter().enumerate() {
                assert!(x.end as usize > i && x.end as usize <= n.len());
            }
            super::frags::read(&f, 0, 448);
        }
    }
    println!("{ok} read, {err} refused");
}

/// The files named in NWD_FILES that can be read, with their elements.
fn loaded() -> Vec<(String, std::sync::Arc<crate::nwlink::Loaded>)> {
    let only = std::env::var("NWD_ONLY").unwrap_or_default();
    read_nwd_list()
        .into_iter()
        .filter(|(n, _)| only.is_empty() || only.split(',').any(|o| o == n))
        .map(|(n, p)| {
            let f = crate::nwlink::Loaded::read(&read_file(&p)).unwrap_or_else(|e| panic!("NWD_FILES: {n} ({p}) cannot be loaded: {e:?}"));
            (n, std::sync::Arc::new(f))
        })
        .collect()
}

/// Where the levels and the building of real files are: levels that fit the shapes stay as
/// Revit has them, and things far away do not make the building larger.
#[test]
#[ignore = "needs NWD_FILES"]
fn heights_of_real_files() {
    for (name, f) in loaded() {
        let u = f.unit_mm();
        let (lo, hi) = f.body();
        let m = |v: f64| (v * u / 10.0).round() / 100.0;
        let levels: Vec<(&str, f64)> = f.info.levels.iter().map(|l| (l.0.as_str(), (l.1 / 10.0).round() / 100.0)).collect();
        println!("FILE {name}: lift {:.0}, levels {levels:?}\n  building {:?} .. {:?} m\n  all      {:?} .. {:?} m", f.info.lift, lo.map(m), hi.map(m), f.m.lo.map(m), f.m.hi.map(m));
    }
}

/// What the elements of real files are taken for.
#[test]
#[ignore = "needs NWD_FILES"]
fn elements_of_real_files() {
    for (name, f) in loaded() {
        let u = f.unit_mm();
        let size = [0, 1, 2].map(|k| ((f.m.hi[k] - f.m.lo[k]) * u / 1000.0 * 100.0).round() / 100.0);
        println!("FILE {name}: {} elements, revit {}, unit {:?} -> {u}, size {size:?} m, triangles {}", f.info.items.len(), f.info.revit, f.m.unit_mm, f.m.triangle_count());
        println!("  levels {:?}", f.info.levels);
        for (k, n) in &f.info.kinds {
            let its: Vec<_> = f.info.items.iter().enumerate().filter(|(_, i)| i.kind == *k).collect();
            let cats = crate::nwlink::tally(its.iter().map(|(_, i)| f.text(i.category)));
            let labels = crate::nwlink::tally(its.iter().map(|(_, i)| f.text(i.typ)));
            let levels = crate::nwlink::tally(its.iter().map(|(_, i)| f.text(i.level)));
            let sys = crate::nwlink::tally(its.iter().map(|(_, i)| f.text(i.system)));
            let (l, a, v) = its.iter().fold((0.0, 0.0, 0.0), |s, (_, i)| (s.0 + i.len, s.1 + i.area, s.2 + i.vol));
            println!("  {n:5} {k:?}: {:?} | {:?} | {:?} | {:?} | {:.1} m {:.1} m2 {:.2} m3 | {}", &cats[..cats.len().min(4)], &labels[..labels.len().min(3)], &levels[..levels.len().min(3)], &sys[..sys.len().min(3)], l / 1e3, a / 1e6, v / 1e9, its.first().map(|(i, _)| f.label(*i)).unwrap_or_default());
            if std::env::var("NWD_MORE").is_ok() {
                let sizes = crate::nwlink::tally(its.iter().map(|(_, i)| f.text(i.size)));
                let kg: f64 = its.iter().map(|(_, i)| i.kg).sum();
                let lens = its.iter().filter(|(_, i)| i.len > 0.0).count();
                println!("        sizes {:?} | {:.1} t from the file, {lens} lengths from the file", &sizes[..sizes.len().min(6)], kg / 1e3);
            }
        }
        if std::env::var("NWD_MORE").is_ok() {
            // the largest elements: one of them should not be a whole building
            let mut big: Vec<usize> = (0..f.info.items.len()).collect();
            big.sort_by_key(|i| std::cmp::Reverse(f.info.items[*i].count));
            for i in big.iter().take(12) {
                let it = &f.info.items[*i];
                println!("  big {:6} pieces {:?} {:?} | {} | {}", it.count, it.kind, it.src, f.label(*i), f.path_of(it.node).replace(crate::nwlink::SEP, " > ").chars().take(150).collect::<String>());
            }
            let srcs = crate::nwlink::tally(f.info.items.iter().map(|i| match i.src {
                crate::nwlink::Src::Revit => "revit",
                crate::nwlink::Src::Plant => "plant",
                crate::nwlink::Src::Ifc => "ifc",
                crate::nwlink::Src::Other => "other",
            }));
            println!("  from {srcs:?}");
        }
    }
}

/// Pictures of real files, and how long they take.
#[test]
#[ignore = "needs NWD_FILES"]
fn pictures_of_real_files() {
    use crate::nwlink::{NwLink, Scene};
    use crate::raster::{self, Batch, Eye, Frame, Shot, Slice, Style};
    use crate::view3d::{v3, Cam3d};
    let Ok(out) = std::env::var("NWD_OUT") else { return };
    let threads = raster::threads();
    let mut fr = Frame::default();
    for (name, f) in loaded() {
        let link = NwLink::new("", &name, f.unit_mm());
        let t = std::time::Instant::now();
        let s = Scene::build(&link, &f, Default::default(), None, 1);
        let build = t.elapsed().as_secs_f64() * 1e3;
        let (w, h) = (900usize, 620usize);
        let save = |what: &str, eye: Eye, style: Style, slices: [Slice; 2], fr: &mut Frame| {
            let mut ms = vec![];
            for (ss, least) in [(1usize, 0.0f32), (1, 2.0), (2, 0.0)] {
                let shot = Shot { eye, w, h, mid: [w as f32 * 0.5, h as f32 * 0.5], ss, style, dark: false, least };
                let b = Batch { geos: &f.m.geos, parts: &s.parts, shown: &s.shown, org: s.org, base: 1, slices, clip: None };
                let t = std::time::Instant::now();
                fr.draw(&[b], &[], &shot, threads);
                let a = t.elapsed().as_secs_f64() * 1e3;
                let img = fr.image(&|_| None, threads);
                ms.push(format!("{a:.0}+{:.0}", t.elapsed().as_secs_f64() * 1e3 - a));
                if ss == 2 {
                    let px: Vec<_> = img.iter().map(|c| { let k = 255 - c.a(); eframe::egui::Color32::from_rgb(c.r() + k, c.g() + k, c.b() + k) }).collect();
                    crate::app::save_png(std::path::Path::new(&format!("{out}/{name}-{what}.png")), &eframe::egui::ColorImage { size: [w, h], pixels: px }).unwrap();
                }
            }
            println!("{name} {what}: draw + picture ms, quick {} / rough {} / fine {}", ms[0], ms[1], ms[2]);
        };
        let (lo, hi) = (s.lo, s.hi);
        let mid = v3((lo[0] + hi[0]) * 0.5, (lo[1] + hi[1]) * 0.5, (lo[2] + hi[2]) * 0.5);
        let fit = |r: crate::view3d::V3, u: crate::view3d::V3| {
            let d = [hi[0] - lo[0], hi[1] - lo[1], hi[2] - lo[2]];
            let (x, y) = ((r.x * d[0]).abs() + (r.y * d[1]).abs() + (r.z * d[2]).abs(), (u.x * d[0]).abs() + (u.y * d[1]).abs() + (u.z * d[2]).abs());
            (w as f32 * 0.95 / x.max(1.0)).min(h as f32 * 0.95 / y.max(1.0))
        };
        let c = Cam3d::home();
        let eye = Eye { right: c.right(), up: c.up(), dir: c.eye(), target: mid, scale: fit(c.right(), c.up()) };
        println!("{name}: {} parts, scene {build:.0} ms", s.parts.len());
        save("3d", eye, Style::Shaded, [Slice::ALL; 2], &mut fr);
        save("near", Eye { scale: eye.scale * 5.0, ..eye }, Style::Shaded, [Slice::ALL; 2], &mut fr);
        let (r, u) = (v3(1.0, 0.0, 0.0), v3(0.0, 1.0, 0.0));
        let top = Eye { right: r, up: u, dir: v3(0.0, 0.0, 1.0), target: mid, scale: fit(r, u) };
        let mut levels: Vec<f32> = f.info.levels.iter().map(|l| l.1 as f32).filter(|z| *z < hi[2] - 500.0 && *z > lo[2] - 500.0).collect();
        if levels.is_empty() {
            levels.push(lo[2]);
        }
        for (i, z) in levels.iter().enumerate().take(4) {
            let next = levels.get(i + 1).copied().unwrap_or(f32::MAX);
            let sl = [Slice { lo: z - 350.0, hi: z + 1200.0, lift: 0.0, on: true }, Slice { lo: z - 350.0, hi: next - 300.0, lift: 1e5, on: true }];
            save(&format!("plan{i}"), top, Style::Plan, sl, &mut fr);
        }
    }
}

/// Which property tabs real files have, on which nodes, with which keys.
#[test]
#[ignore = "needs NWD_FILES"]
fn tabs_of_real_files() {
    use std::collections::BTreeMap;
    for (name, path) in read_nwd_list() {
        let m = load(&read_file(&path)).unwrap_or_else(|e| panic!("NWD_FILES: {path} cannot be loaded: {e:?} {}", e.text(true)));
        // tab → (nodes, depths, tags, examples, keys → (count, examples))
        type Keys = BTreeMap<String, (usize, Vec<String>)>;
        let mut tabs: BTreeMap<String, (usize, BTreeMap<u16, usize>, BTreeMap<String, usize>, Vec<String>, Keys)> = Default::default();
        let mut with = BTreeMap::<u16, (usize, usize)>::new();
        for (i, n) in m.nodes.iter().enumerate() {
            let ts = m.node_tabs(i as u32);
            let e = with.entry(n.depth).or_default();
            e.0 += 1;
            e.1 += (!ts.is_empty()) as usize;
            for t in ts {
                let tab = &m.book.tabs[*t as usize];
                let k = format!("{} [{}]", m.book.s(tab.internal), m.book.s(tab.name));
                let e = tabs.entry(k).or_default();
                e.0 += 1;
                *e.1.entry(n.depth).or_default() += 1;
                *e.2.entry(format!("{}:{:x}", n.tag, n.flags)).or_default() += 1;
                if e.3.len() < 3 {
                    e.3.push(m.name(i as u32).chars().take(40).collect());
                }
                for p in m.book.tab_props(*t) {
                    let v = match p.v {
                        PV::Str(s) => m.book.s(s).chars().take(30).collect(),
                        PV::Len(v) => format!("len {v:.3}"),
                        PV::Area(v) => format!("area {v:.3}"),
                        PV::Vol(v) => format!("vol {v:.3}"),
                        PV::Num(v) => format!("{v:.3}"),
                        PV::Angle(v) => format!("angle {v:.3}"),
                        PV::Int(v) => v.to_string(),
                        PV::Bool(v) => v.to_string(),
                        PV::Time(v) => format!("time {v}"),
                        PV::None => "-".into(),
                    };
                    let key = format!("{} [{}]", m.book.internal(p.key), m.book.shown(p.key));
                    let x = e.4.entry(key).or_default();
                    x.0 += 1;
                    if x.1.len() < 4 && !x.1.contains(&v) {
                        x.1.push(v);
                    }
                }
            }
        }
        println!("FILE {name}");
        println!("  nodes with tabs by depth: {:?}", with.iter().map(|(d, (a, b))| (*d, *a, *b)).collect::<Vec<_>>());
        let mut v: Vec<_> = tabs.into_iter().collect();
        v.sort_by_key(|x| std::cmp::Reverse(x.1 .0));
        for (k, (n, depths, tags, ex, keys)) in v.iter().take(25) {
            println!("TAB {k}: {n} nodes, depths {:?}, tags {:?}, e.g. {ex:?}", depths.iter().take(8).collect::<Vec<_>>(), tags.iter().take(5).collect::<Vec<_>>());
            let mut ks: Vec<_> = keys.iter().collect();
            ks.sort_by_key(|x| std::cmp::Reverse(x.1 .0));
            let most = if k.starts_with("AVEVA") { 80 } else { 16 };
            for (key, (c, ex)) in ks.iter().take(most) {
                println!("     {c:8} {key}: {ex:?}");
            }
        }
    }
}

/// What the nodes of plant and IFC models say they are (AVEVA "Type", IFC "IfcClass"), where
/// they sit and how many pieces of geometry each kind holds.
#[test]
#[ignore = "needs NWD_FILES"]
fn types_of_real_files() {
    use std::collections::BTreeMap;
    for (name, path) in read_nwd_list() {
        let m = load(&read_file(&path)).unwrap_or_else(|e| panic!("NWD_FILES: {path} cannot be loaded: {e:?} {}", e.text(true)));
        let mut ty = vec![NONE; m.nodes.len()];
        for i in 0..m.nodes.len() {
            for t in m.node_tabs(i as u32) {
                let tab = m.book.s(m.book.tabs[*t as usize].internal);
                for p in m.book.tab_props(*t) {
                    let k = m.book.shown(p.key);
                    if let (true, PV::Str(s)) = ((tab == "AVEVA" && k == "Type") || (tab == "Element" && k == "IfcClass"), p.v) {
                        ty[i] = s;
                    }
                }
            }
        }
        // type → nodes, depths, pieces right below, pieces in all, parents, leaves among them
        #[derive(Default)]
        struct T {
            n: usize,
            depth: BTreeMap<u16, usize>,
            own: usize,
            all: usize,
            up: BTreeMap<String, usize>,
            leaf: usize,
            ex: Vec<String>,
        }
        let mut all: BTreeMap<String, T> = Default::default();
        let tname = |i: usize| if ty[i] == NONE { "-".to_string() } else { m.book.s(ty[i]).to_string() };
        for (i, n) in m.nodes.iter().enumerate() {
            if ty[i] == NONE {
                continue;
            }
            let mut up = n.parent;
            while up != NONE && ty[up as usize] == NONE {
                up = m.nodes[up as usize].parent;
            }
            let e = all.entry(tname(i)).or_default();
            e.n += 1;
            *e.depth.entry(n.depth).or_default() += 1;
            *e.up.entry(if up == NONE { "-".into() } else { tname(up as usize) }).or_default() += 1;
            e.leaf += (n.tag == 22) as usize;
            if e.ex.len() < 3 {
                e.ex.push(m.name(i as u32).chars().take(36).collect());
            }
        }
        let mut loose = 0;
        for f in &m.frags {
            let mut n = f.node;
            let mut first = true;
            let mut any = false;
            while n != NONE {
                if ty[n as usize] != NONE {
                    let e = all.get_mut(&tname(n as usize)).unwrap();
                    e.all += 1;
                    if first {
                        e.own += 1;
                        first = false;
                    }
                    any = true;
                }
                n = m.nodes[n as usize].parent;
            }
            loose += (!any) as usize;
        }
        println!("FILE {name}: pieces without any type above them {loose} of {}", m.frags.len());
        // where those are: the names down to depth 6, and the tabs on the way
        let mut at: BTreeMap<String, (usize, String)> = Default::default();
        for f in &m.frags {
            let mut path = vec![];
            let mut n = f.node;
            let mut typed = false;
            while n != NONE {
                typed |= ty[n as usize] != NONE;
                path.push(n);
                n = m.nodes[n as usize].parent;
            }
            if typed {
                continue;
            }
            path.reverse();
            let key: Vec<String> = path.iter().skip(1).take(6).map(|n| m.name(*n).chars().take(30).collect()).collect();
            let tabs: Vec<String> = path.iter().map(|n| m.node_tabs(*n).iter().map(|t| m.book.s(m.book.tabs[*t as usize].internal).to_string()).collect::<Vec<_>>().join("+")).collect();
            let e = at.entry(key.join(" > ")).or_insert((0, format!("depth {} tags {:?} tabs {:?}", path.len(), path.iter().map(|n| format!("{}:{:x}", m.nodes[*n as usize].tag, m.nodes[*n as usize].flags)).collect::<Vec<_>>(), tabs)));
            e.0 += 1;
        }
        let mut v: Vec<_> = at.into_iter().collect();
        v.sort_by_key(|x| std::cmp::Reverse(x.1 .0));
        for (k, (n, ex)) in v.iter().take(15) {
            println!("  loose {n:7} {k}\n          {ex}");
        }
        // a few of those places, three steps down
        let mut shown = 0;
        for (k, _) in v.iter().take(4) {
            let names: Vec<&str> = k.split(" > ").collect();
            let Some(top) = m.frags.iter().map(|f| f.node).find(|n| {
                let mut x = *n;
                let mut path = vec![];
                while x != NONE {
                    path.push(m.name(x).chars().take(30).collect::<String>());
                    x = m.nodes[x as usize].parent;
                }
                path.reverse();
                path.len() > names.len() && path[1..=names.len()].iter().zip(&names).all(|(a, b)| a == b)
            }) else { continue };
            let mut n = top;
            while m.nodes[n as usize].depth as usize > names.len() {
                n = m.nodes[n as usize].parent;
            }
            println!("  under {}:", m.name(n));
            let show = |n: u32, pad: &str| println!("    {pad}{} [{}:{:x}] tabs {}", m.name(n), m.nodes[n as usize].tag, m.nodes[n as usize].flags, m.node_tabs(n).len());
            for c in m.children(n).take(3) {
                show(c, "");
                for d in m.children(c).take(3) {
                    show(d, "  ");
                    for e in m.children(d).take(3) {
                        show(e, "    ");
                    }
                }
            }
            shown += 1;
            if shown == 3 {
                break;
            }
        }
        // the parts of the model two and three steps down: where their pieces are (m)
        let unit = m.unit_mm.unwrap_or(1.0) / 1000.0;
        let mut parts: BTreeMap<u32, Vec<[f64; 3]>> = Default::default();
        for f in &m.frags {
            let mut n = f.node;
            while n != NONE && m.nodes[n as usize].depth > 3 {
                n = m.nodes[n as usize].parent;
            }
            if n == NONE || m.nodes[n as usize].depth < 2 {
                continue;
            }
            let (lo, hi) = m.frag_box(f);
            parts.entry(n).or_default().push([0, 1, 2].map(|k| (lo[k] + hi[k]) * 0.5 * unit));
        }
        for (n, c) in &parts {
            let q = |k: usize, p: f64| {
                let mut v: Vec<f64> = c.iter().map(|x| x[k]).collect();
                v.sort_by(f64::total_cmp);
                v[((v.len() - 1) as f64 * p) as usize]
            };
            let up = m.nodes[*n as usize].parent;
            println!(
                "  part {} > {}: {} pieces, middles x {:.0}|{:.0}|{:.0}|{:.0} y {:.0}|{:.0}|{:.0}|{:.0} z {:.0}|{:.0}|{:.0}",
                m.name(up).chars().take(30).collect::<String>(),
                m.name(*n).chars().take(40).collect::<String>(),
                c.len(),
                q(0, 0.0), q(0, 0.05), q(0, 0.95), q(0, 1.0),
                q(1, 0.0), q(1, 0.05), q(1, 0.95), q(1, 1.0),
                q(2, 0.0), q(2, 0.5), q(2, 1.0)
            );
        }
        let mut v: Vec<_> = all.into_iter().collect();
        v.sort_by_key(|x| std::cmp::Reverse(x.1.n));
        for (k, t) in v.iter().take(70) {
            let mut up: Vec<_> = t.up.iter().collect();
            up.sort_by_key(|x| std::cmp::Reverse(*x.1));
            println!("  {k:22} {:7} nodes ({} leaves) depth {:?} pieces own {} all {} | in {:?} | {:?}", t.n, t.leaf, t.depth.iter().take(4).collect::<Vec<_>>(), t.own, t.all, &up[..up.len().min(3)], t.ex);
        }
    }
}

/// Memory the test uses now and at most (MB), on Windows.
fn memory() -> (usize, usize) {
    #[cfg(windows)]
    {
        #[repr(C)]
        #[derive(Default)]
        struct Counters {
            cb: u32,
            faults: u32,
            peak: usize,
            now: usize,
            rest: [usize; 6],
        }
        #[link(name = "kernel32")]
        extern "system" {
            fn GetCurrentProcess() -> isize;
            fn K32GetProcessMemoryInfo(h: isize, c: *mut Counters, cb: u32) -> i32;
        }
        let mut c = Counters { cb: std::mem::size_of::<Counters>() as u32, ..Default::default() };
        // SAFETY: the counters are as large as said, and the handle is this process
        if unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut c, c.cb) } != 0 {
            return (c.now >> 20, c.peak >> 20);
        }
    }
    (0, 0)
}

/// What each step costs for real files: time and memory.
#[test]
#[ignore = "needs NWD_FILES"]
fn costs_of_real_files() {
    use crate::nwlink::{NwLink, Scene};
    use crate::raster::{self, Batch, Eye, Frame, Shot, Slice, Style};
    use crate::view3d::{v3, Cam3d};
    for (name, path) in read_nwd_list() {
        let t = std::time::Instant::now();
        let d = read_file(&path);
        let ms = |t: &std::time::Instant| t.elapsed().as_millis();
        println!("FILE {name}: read {} ms, memory {:?} MB", ms(&t), memory());
        let t = std::time::Instant::now();
        let f = match crate::nwlink::Loaded::read(&d) {
            Ok(f) => std::sync::Arc::new(f),
            Err(e) => {
                println!("  error {e:?}");
                continue;
            }
        };
        drop(d);
        let g = &f.m.geos;
        println!("  loaded and sorted {} ms, memory {:?} MB", ms(&t), memory());
        println!("  records {} vertices {} indices {} poses {} pieces {} nodes {} items {}", g.recs.len(), g.pos.len(), g.idx.len(), f.m.poses.len(), f.m.frags.len(), f.m.nodes.len(), f.info.items.len());
        let mut used = vec![0u32; g.recs.len()];
        for fr in &f.m.frags {
            used[fr.rec as usize] += 1;
        }
        let shared = used.iter().filter(|u| **u > 1).count();
        let most = used.iter().max().copied().unwrap_or(0);
        println!("  records used more than once {shared}, most uses {most}");
        let t = std::time::Instant::now();
        let b = f.body();
        println!("  body {} ms: {:?} .. {:?}", ms(&t), b.0, b.1);
        let t = std::time::Instant::now();
        let g = f.ground();
        println!("  ground {} ms: {g:.3}", ms(&t));
        let t = std::time::Instant::now();
        let n = f.measures().iter().filter(|m| m.len > 0.0 || m.area > 0.0 || m.vol > 0.0).count();
        println!("  measures {} ms: {n} measured, memory {:?} MB", ms(&t), memory());
        let link = NwLink::new("", &name, f.unit_mm());
        let t = std::time::Instant::now();
        let s = Scene::build(&link, &f, Default::default(), None, 1);
        println!("  scene {} ms, {} parts, {} shown, memory {:?} MB", ms(&t), s.parts.len(), s.shown.len(), memory());
        let (lo, hi) = (s.lo, s.hi);
        let mid = v3((lo[0] + hi[0]) * 0.5, (lo[1] + hi[1]) * 0.5, (lo[2] + hi[2]) * 0.5);
        let c = Cam3d::home();
        let (w, h) = (900usize, 620usize);
        let d3 = [hi[0] - lo[0], hi[1] - lo[1], hi[2] - lo[2]];
        let (r, u) = (c.right(), c.up());
        let (x, y) = ((r.x * d3[0]).abs() + (r.y * d3[1]).abs() + (r.z * d3[2]).abs(), (u.x * d3[0]).abs() + (u.y * d3[1]).abs() + (u.z * d3[2]).abs());
        let eye = Eye { right: r, up: u, dir: c.eye(), target: mid, scale: (w as f32 * 0.95 / x.max(1.0)).min(h as f32 * 0.95 / y.max(1.0)) };
        let mut fr = Frame::default();
        for (ss, least) in [(1usize, 2.0f32), (1, 0.0), (2, 0.0)] {
            let shot = Shot { eye, w, h, mid: [w as f32 * 0.5, h as f32 * 0.5], ss, style: Style::Shaded, dark: false, least };
            let b = Batch { geos: &f.m.geos, parts: &s.parts, shown: &s.shown, org: s.org, base: 1, slices: [Slice::ALL; 2], clip: None };
            let t = std::time::Instant::now();
            fr.draw(&[b], &[], &shot, raster::threads());
            println!("  draw ss {ss} least {least}: {} ms", ms(&t));
        }
        println!("  memory at the end {:?} MB", memory());
    }
}

/// The rows the quantities of real files make, kind by kind: how many and what they are called.
#[test]
#[ignore = "needs NWD_FILES"]
fn rows_of_real_files() {
    use crate::nwlink::{NwLink, Scene};
    for (name, f) in loaded() {
        let link = NwLink { hidden: vec![], ..NwLink::new("", &name, f.unit_mm()) };
        let s = Scene::build(&link, &f, Default::default(), None, 1);
        let t0 = std::time::Instant::now();
        let twins = f.twin_count();
        let took = t0.elapsed().as_millis();
        let rows = crate::nwqty::rows(&s, &[], false, false);
        println!("FILE {name}: {} rows of {} elements, {twins} copies left out (found in {took} ms)", rows.len(), f.info.items.len());
        let mut kinds: Vec<_> = crate::nwlink::Kind::ALL.iter().map(|k| (*k, rows.iter().filter(|r| r.kind == *k).collect::<Vec<_>>())).filter(|x| !x.1.is_empty()).collect();
        kinds.sort_by_key(|x| std::cmp::Reverse(x.1.len()));
        // NWD_KIND: more about one kind
        let want = std::env::var("NWD_KIND").unwrap_or_default();
        for (k, rs) in kinds {
            let single = rs.iter().filter(|r| r.sum.n == 1).count();
            let mut src: std::collections::BTreeMap<String, usize> = Default::default();
            for r in &rs {
                for i in &r.items {
                    *src.entry(format!("{:?}", f.info.items[*i as usize].src)).or_default() += 1;
                }
            }
            println!("  {:?}: {} rows, {} of them of one element, {} elements, from {src:?}", k, rs.len(), single, rs.iter().map(|r| r.sum.n).sum::<usize>());
            let more = format!("{k:?}") == want;
            for r in rs.iter().take(if more { 40 } else { 6 }) {
                let u = r.unit();
                println!("      {} | {} | {} | {:.1} {} | kg {:.0}", r.item, r.spec, r.system, r.sum.get(u), u.name(), r.sum.get(crate::nwqty::Unit::Kg));
            }
            if !more {
                continue;
            }
            let mut specs: std::collections::HashMap<&str, usize> = Default::default();
            for r in &rs {
                *specs.entry(r.spec.as_str()).or_default() += r.sum.n;
            }
            let mut specs: Vec<_> = specs.into_iter().collect();
            specs.sort_by_key(|x| std::cmp::Reverse(x.1));
            println!("    {} sizes, most: {:?}", specs.len(), &specs[..specs.len().min(40)]);
            let value = |p: &Prop| match p.v {
                PV::Str(s) => f.m.book.s(s).chars().take(60).collect(),
                PV::Len(v) | PV::Area(v) | PV::Vol(v) | PV::Num(v) | PV::Angle(v) => format!("{v:.3}"),
                PV::Int(v) => v.to_string(),
                PV::Bool(v) => v.to_string(),
                PV::Time(v) => v.to_string(),
                PV::None => "-".to_string(),
            };
            let step = (rs.len() / 6).max(1);
            for r in rs.iter().step_by(step).take(6) {
                let it = &f.info.items[r.items[0] as usize];
                for (what, node) in [("ITEM", it.node), ("OWNER", f.m.nodes[it.node as usize].parent)] {
                    if node == NONE {
                        continue;
                    }
                    println!("    {what} {} ({} parts)", f.m.name(node), it.count);
                    for t in f.m.node_tabs(node) {
                        let tab = f.m.book.s(f.m.book.tabs[*t as usize].name);
                        for p in f.m.book.tab_props(*t) {
                            println!("        {tab} / {} = {}", f.m.book.shown(p.key), value(p));
                        }
                    }
                }
            }
        }
    }
}

/// Elements whose names have one of some words (NWD_FIND, by commas) in them: what they are
/// taken for, how large they are and what some of them say they are.
#[test]
#[ignore = "needs NWD_FILES"]
fn found_in_real_files() {
    let find = std::env::var("NWD_FIND").unwrap_or_default().to_uppercase();
    for (name, f) in loaded() {
        let u = f.unit_mm();
        let ms = f.measures();
        println!("FILE {name}");
        for word in find.split(',').filter(|w| !w.is_empty()) {
            let all: Vec<usize> = (0..f.info.items.len()).filter(|i| f.m.name(f.info.items[*i].node).to_uppercase().contains(word)).collect();
            let mut kinds: std::collections::BTreeMap<String, (usize, f64)> = Default::default();
            for i in &all {
                let e = kinds.entry(format!("{:?}", f.info.items[*i].kind)).or_default();
                e.0 += 1;
                e.1 += ms[*i].vol * u * u * u / 1e9;
            }
            println!("  {word}: {} elements, by kind (count, m3) {kinds:?}", all.len());
            let step = (all.len() / 8).max(1);
            for i in all.iter().step_by(step).take(8) {
                let it = &f.info.items[*i];
                let (lo, hi) = f.item_box(it).unwrap_or(([0.0; 3], [0.0; 3]));
                let d = [0, 1, 2].map(|k| ((hi[k] - lo[k]) * u).round());
                let ty: Vec<String> = [it.node, f.m.nodes[it.node as usize].parent]
                    .iter()
                    .filter(|n| **n != NONE)
                    .flat_map(|n| f.m.node_tabs(*n).iter().flat_map(|t| f.m.book.tab_props(*t)).filter(|p| matches!(f.m.book.shown(p.key), "Type" | "Purpose" | "Function" | "Description" | "Spref" | "Matref")).map(|p| format!("{}={}", f.m.book.shown(p.key), match p.v { PV::Str(s) => f.m.book.s(s), _ => "?" })).collect::<Vec<_>>())
                    .collect();
                let recs: Vec<String> = (it.first..it.first + it.count.min(3))
                    .filter_map(|k| {
                        let fr = f.m.frags.get(*f.info.order.get(k as usize)? as usize)?;
                        let r = f.m.geos.recs.get(fr.rec as usize)?;
                        Some(format!("{:?} {}t", r.kind, r.tri_count()))
                    })
                    .collect();
                println!("    {:?} {:?} | {} | box {d:?} mm | vol {:.3} m3 | {} parts {recs:?} | {ty:?} | kind of node {:?}", it.kind, it.src, f.m.name(it.node).chars().take(70).collect::<String>(), ms[*i].vol * u * u * u / 1e9, it.count, f.m.book.key_pair(f.m.nodes[it.node as usize].kind));
            }
        }
    }
}

/// Elements that are in a file twice: the same kind, name and box (to 5 mm), and in which of
/// the files put together they are.
#[test]
#[ignore = "needs NWD_FILES"]
fn twins_of_real_files() {
    use std::collections::{BTreeMap, HashMap};
    for (name, f) in loaded() {
        let u = f.unit_mm();
        let file_of = |mut n: u32| {
            while f.m.nodes[n as usize].depth > 1 && f.m.nodes[n as usize].parent != NONE {
                n = f.m.nodes[n as usize].parent;
            }
            f.m.name(n).to_string()
        };
        for named in [true, false] {
            let mut seen: HashMap<(crate::nwlink::Kind, String, [i64; 6]), Vec<usize>> = HashMap::new();
            for (i, it) in f.info.items.iter().enumerate() {
                let Some((lo, hi)) = f.item_box(it) else { continue };
                let r = |v: f64| (v * u / 5.0).round() as i64;
                let n = if named { f.m.name(it.node).to_string() } else { String::new() };
                seen.entry((it.kind, n, [r(lo[0]), r(lo[1]), r(lo[2]), r(hi[0]), r(hi[1]), r(hi[2])])).or_default().push(i);
            }
            let mut by_kind: BTreeMap<String, (usize, usize)> = Default::default();
            let mut pairs: BTreeMap<(String, String), usize> = Default::default();
            let mut examples = vec![];
            for ((k, _, _), v) in &seen {
                let e = by_kind.entry(format!("{k:?}")).or_default();
                e.0 += v.len();
                if v.len() > 1 {
                    e.1 += v.len() - 1;
                    *pairs.entry((file_of(f.info.items[v[0]].node), file_of(f.info.items[v[1]].node))).or_default() += v.len() - 1;
                    if examples.len() < 8 {
                        examples.push(v.iter().map(|i| f.m.name(f.info.items[*i].node).chars().take(50).collect::<String>()).collect::<Vec<_>>());
                    }
                }
            }
            let extra: usize = by_kind.values().map(|x| x.1).sum();
            println!("FILE {name} ({}): {extra} extra copies of {} elements", if named { "same name and box" } else { "same box" }, f.info.items.len());
            for (k, (n, x)) in &by_kind {
                if *x > 0 {
                    println!("  {k}: {x} extra of {n}");
                }
            }
            println!("  in files: {pairs:?}");
            println!("  e.g. {examples:?}");
        }
    }
}

/// What is measured in some elements of one kind (NWD_KIND) that have no size: their boxes,
/// pieces and measures.
#[test]
#[ignore = "needs NWD_FILES"]
fn measures_of_real_files() {
    let kind = std::env::var("NWD_KIND").unwrap_or_default();
    for (name, f) in loaded() {
        let u = f.unit_mm();
        let all: Vec<usize> = (0..f.info.items.len()).filter(|i| format!("{:?}", f.info.items[*i].kind) == kind && f.text(f.info.items[*i].size).is_empty()).collect();
        let (mut with_len, mut with_vol) = (0, 0);
        let ms = f.measures();
        for i in &all {
            with_len += (ms[*i].len > 0.0 || f.info.items[*i].len > 0.0) as usize;
            with_vol += (ms[*i].vol > 0.0) as usize;
        }
        println!("FILE {name}: {} {kind} without size, {with_len} with a length, {with_vol} with a volume", all.len());
        for i in all.iter().step_by((all.len() / 30).max(1)).take(30) {
            let it = &f.info.items[*i];
            let (lo, hi) = f.item_box(it).unwrap_or(([0.0; 3], [0.0; 3]));
            let d = [0, 1, 2].map(|k| ((hi[k] - lo[k]) * u).round());
            let m = &ms[*i];
            let recs: Vec<String> = (it.first..it.first + it.count.min(3))
                .filter_map(|k| {
                    let fr = f.m.frags.get(*f.info.order.get(k as usize)? as usize)?;
                    let r = f.m.geos.recs.get(fr.rec as usize)?;
                    Some(format!("{:?} {}t", r.kind, r.tri_count()))
                })
                .collect();
            println!("  {} | {} parts {recs:?} | box {d:?} mm | len {:.0} vol {:.4} m3", f.m.name(it.node).chars().take(60).collect::<String>(), it.count, m.len * u, m.vol * u * u * u / 1e9);
        }
    }
}

/// The files put together in real files: their unit, where they lie, and whether their pipes
/// are as thick as their size says (a file of another unit left unscaled would make them
/// thicker or thinner by the ratio of the units).
#[test]
#[ignore = "needs NWD_FILES"]
fn files_inside_real_files() {
    for (name, f) in loaded() {
        let u = f.unit_mm();
        println!("FILE {name}: unit {u} mm, notes {:?}", f.m.warns);
        for s in &f.m.sources {
            let end = f.m.nodes.get(s.node as usize).map_or(s.node, |n| n.end);
            let its: Vec<usize> = (0..f.info.items.len()).filter(|i| (s.node..end).contains(&f.info.items[*i].node)).collect();
            let (mut lo, mut hi) = ([f64::MAX; 3], [f64::MIN; 3]);
            let mut ratios = vec![];
            for i in &its {
                let it = &f.info.items[*i];
                let Some((a, b)) = f.item_box(it) else { continue };
                for k in 0..3 {
                    lo[k] = lo[k].min(a[k] * u / 1000.0);
                    hi[k] = hi[k].max(b[k] * u / 1000.0);
                }
                // a straight pipe lying along x or y: its two small sides are its outside diameter
                let size = f.text(it.size);
                let Some(dn) = size.strip_prefix('Ø').and_then(|d| d.parse::<f64>().ok()).filter(|d| *d > 0.0) else { continue };
                let mut d = [0, 1, 2].map(|k| (b[k] - a[k]) * u);
                d.sort_by(f64::total_cmp);
                if format!("{:?}", it.kind) == "Pipe" && d[2] > 4.0 * d[1] && d[1] < 1.2 * d[0] {
                    ratios.push(d[0] / dn);
                }
            }
            ratios.sort_by(f64::total_cmp);
            let mid = ratios.get(ratios.len() / 2).copied().unwrap_or(0.0);
            let size = [0, 1, 2].map(|k| ((hi[k] - lo[k]) * 10.0).round() / 10.0);
            let at = lo.map(|v| (v * 10.0).round() / 10.0);
            println!("  {:?} unit {} ({:?} mm): {} elements, from {at:?} m, size {size:?} m, {} straight pipes, outside/size {mid:.2}", s.path.rsplit(['\\', '/']).next().unwrap_or(""), s.unit, crate::nwd::unit_of_code(s.unit), its.len(), ratios.len());
            // where they are, by squares of 500 m (and how high)
            let mut cells: std::collections::BTreeMap<(i64, i64), (usize, f64, f64)> = Default::default();
            for i in &its {
                let Some((a, b)) = f.item_box(&f.info.items[*i]) else { continue };
                let c = [0, 1, 2].map(|k| (a[k] + b[k]) * 0.5 * u / 1000.0);
                let e = cells.entry(((c[0] / 500.0).floor() as i64, (c[1] / 500.0).floor() as i64)).or_insert((0, f64::MAX, f64::MIN));
                e.0 += 1;
                e.1 = e.1.min(c[2]);
                e.2 = e.2.max(c[2]);
            }
            let mut cells: Vec<_> = cells.into_iter().collect();
            cells.sort_by(|a, b| b.1 .0.cmp(&a.1 .0));
            for ((x, y), (n, zl, zh)) in cells.iter().take(8) {
                println!("    {n:>7} at x {}..{} y {}..{} m, z {zl:.0}..{zh:.0} m", x * 500, x * 500 + 500, y * 500, y * 500 + 500);
            }
            if cells.len() > 8 {
                println!("    and {} elements in {} other squares", cells[8..].iter().map(|c| c.1 .0).sum::<usize>(), cells.len() - 8);
            }
        }
    }
}

/// Boxes of the elements of one kind (NWD_ONLY and NWD_KIND choose).
#[test]
#[ignore = "needs NWD_FILES"]
fn boxes_of_real_files() {
    use crate::nwlink::{NwLink, Scene};
    let kind = std::env::var("NWD_KIND").unwrap_or_default();
    for (name, f) in loaded() {
        let link = NwLink { hidden: vec![], ..NwLink::new("", &name, f.unit_mm()) };
        let s = Scene::build(&link, &f, Default::default(), None, 1);
        println!("FILE {name}");
        for (i, it) in f.info.items.iter().enumerate().filter(|(_, it)| it.kind.key() == format!("kind:{kind}")) {
            let (lo, hi) = s.boxes[i];
            println!("  {} | {} | x {:.0}..{:.0} y {:.0}..{:.0} z {:.0}..{:.0} | len {:.0} | hidden {} parts {}", f.text(it.level), f.label(i), lo[0], hi[0], lo[1], hi[1], lo[2], hi[2], it.len, f.m.nodes[it.node as usize].hidden(), it.count);
        }
    }
}
