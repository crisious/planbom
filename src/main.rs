#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
#![allow(float_literal_f32_fallback, dead_code)]
#![recursion_limit = "256"]
//! PlanBOM - floor plan / MEP layout tool with a ribbon interface,
//! a live 3D view and quantity (bill of materials) schedules.

mod aibom;
mod aiauto;
mod aicli;
mod aicopilot;
mod airflow;
mod app;
mod array;
mod autobim;
mod autoroute;
mod bimcheck;
mod brief;
mod cad;
mod cadqty;
mod clash;
mod cobie;
mod convert;
mod demo;
mod demo_coord;
mod demo_drawings;
mod demo_nwd;
mod drawcheck;
mod dxfout;
mod examples;
mod fabspool;
mod floorplan;
mod mepnet;
mod coverage;
mod mepdim;
mod engineering;
mod heat;
mod hvacload;
mod i18n;
mod icons;
mod kecpanel;
mod kestimate;
#[cfg(not(target_arch = "wasm32"))]
mod mcp;
mod mepeng;
mod model;
mod nfpc;
mod nwd;
mod nwbuild;
mod nwimport;
mod nwlink;
mod nwplant;
mod nwqty;
mod nwsample;
mod nwui;
mod nwview;
mod openbim;
mod p21;
mod pdfplot;
mod planscript;
mod solids;
mod stepout;
mod raster;
mod options;
mod panels;
mod parts;
mod plan;
#[cfg(test)]
mod props_tests;
#[cfg(test)]
mod props2g_tests;
#[cfg(test)]
mod props2i_tests;
#[cfg(test)]
mod props2j_tests;
#[cfg(test)]
mod props2m_tests;
#[cfg(test)]
mod props2o_tests;
mod platform;
mod revdiff;
mod runtable;
mod ribbon;
mod sample;
mod schedule;
mod start;
mod tags;
mod theme;
mod underlay;
mod undo;
mod view3d;
mod xmlmini;
mod ziputil;
#[cfg(test)]
mod cobie_tests;
#[cfg(test)]
mod bcf_tests;
#[cfg(test)]
mod bcfin_tests;
#[cfg(test)]
mod csv_tests;
#[cfg(test)]
mod uipng;

#[cfg(not(target_arch = "wasm32"))]
use eframe::egui;

/// Web page entry: start the app on the page's canvas.
#[cfg(target_arch = "wasm32")]
fn main() {
    use wasm_bindgen::JsCast as _;
    platform::ask_before_leaving();
    wasm_bindgen_futures::spawn_local(async {
        let Some(document) = web_sys::window().and_then(|w| w.document()) else { return };
        let Some(canvas) = document.get_element_by_id("planbom_canvas").and_then(|c| c.dyn_into::<web_sys::HtmlCanvasElement>().ok()) else { return };
        // PlanBOM.html#parts opens straight into the part modeller
        let hash = web_sys::window().and_then(|w| w.location().hash().ok()).unwrap_or_default();
        let started = eframe::WebRunner::new()
            .start(
                canvas,
                eframe::WebOptions::default(),
                Box::new(move |cc| {
                    let mut app = app::App::new(cc, None, None, None);
                    if hash == "#parts" {
                        app.start.open = false;
                        app.part_edit();
                    }
                    Ok(Box::new(app))
                }),
            )
            .await;
        if let Some(el) = document.get_element_by_id("planbom_loading") {
            match started {
                Ok(()) => el.remove(),
                Err(e) => el.set_inner_html(&format!("PlanBOM을 시작하지 못했습니다 (WebGL2가 필요합니다).<br>Could not start PlanBOM (WebGL2 is needed).<br><small>{e:?}</small>")),
            }
        }
    });
}

/// The command line, read by `parse_args` (cli-8, 3단계 MCP 규칙 14).
#[cfg(not(target_arch = "wasm32"))]
#[derive(Debug, Default, Clone, PartialEq)]
pub struct CliArgs {
    pub shot: Option<std::path::PathBuf>,
    pub open_file: Option<std::path::PathBuf>,
    pub demo: Option<String>,
    pub mcp_mode: bool,
    pub mcp_standalone: bool,
    pub mcp_sandbox: Option<std::path::PathBuf>,
    pub mcp_allow_write: bool,
    pub out_path: Option<std::path::PathBuf>,
    pub auto_bim_brief: Option<std::path::PathBuf>,
    pub live_cli: bool,
    pub provider:Option<String>,
    pub auto_bim_flag: bool,
    /// Options this program does not know.
    pub unknown: Vec<String>,
    /// What is wrong with `--out` or `--mcp-sandbox` (a missing value, an option where the value goes).
    pub bad: Option<String>,
    /// Plain arguments beyond the first (the file to open).
    pub extra: Vec<String>,
    /// cli-10: options given more than once.
    pub repeated: Vec<String>,
    /// 3.3 (files-5): arguments (1-based) that are not valid text.
    pub unreadable: Vec<usize>,
    /// 3.3 (files-2): options that only a console run uses (`--out`, `--allow-write`,
    /// `--live-cli`), so a wrong command with them never opens the window.
    pub console_only: Vec<String>,
}

#[cfg(not(target_arch = "wasm32"))]
impl CliArgs {
    /// A mode that runs without a window and writes to the console.
    pub fn console_mode(&self) -> bool {
        self.auto_bim_flag || self.mcp_mode || self.mcp_standalone || self.mcp_sandbox.is_some() || !self.console_only.is_empty()
    }

    /// A console mode that can run (an option such as `--out` alone cannot).
    pub fn runnable(&self) -> bool {
        self.auto_bim_flag || self.mcp_mode || self.mcp_standalone || self.mcp_sandbox.is_some()
    }
}

/// 3.3 (files-5): the arguments as the system gives them; one that is not valid text is
/// kept (with its bad characters replaced) and its place noted, so `main` stops with a
/// message instead of a panic.
#[cfg(not(target_arch = "wasm32"))]
pub fn parse_args_os(argv: Vec<std::ffi::OsString>) -> CliArgs {
    let mut unreadable = Vec::new();
    let text: Vec<String> = argv
        .into_iter()
        .enumerate()
        .map(|(i, a)| match a.into_string() {
            Ok(s) => s,
            Err(a) => {
                unreadable.push(i + 1);
                a.to_string_lossy().to_string()
            }
        })
        .collect();
    let mut c = parse_args(text);
    c.unreadable = unreadable;
    c
}

/// Read the arguments (without the program name). Nothing is printed here; `main` tells
/// what is wrong once the console is joined.
#[cfg(not(target_arch = "wasm32"))]
pub fn parse_args(argv: Vec<String>) -> CliArgs {
    let mut c = CliArgs::default();
    let mut seen: Vec<String> = Vec::new();
    let mut args = argv.into_iter().peekable();
    // 3.3 (files-2): the next argument as a value, unless it is the next option (then it is
    // left to be read as one)
    fn next_value(args: &mut std::iter::Peekable<std::vec::IntoIter<String>>, opt: &str, what: &str, bad: &mut Option<String>) -> Option<String> {
        if let Some(p) = args.peek().filter(|p| p.starts_with("--")) {
            *bad = Some(format!("{opt} 뒤에 {what} 아니라 {p}이 있습니다."));
            return None;
        }
        value(args.next(), opt, what, bad)
    }
    // a value that is there and is not the next option
    fn value(next: Option<String>, opt: &str, what: &str, bad: &mut Option<String>) -> Option<String> {
        match next {
            Some(p) if p.is_empty() => {
                *bad = Some(format!("{opt} 뒤에 {what} 없습니다."));
                None
            }
            Some(p) if p.starts_with("--") => {
                *bad = Some(format!("{opt} 뒤에 {what} 아니라 {p}이 있습니다."));
                None
            }
            Some(p) => Some(p),
            None => {
                *bad = Some(format!("{opt} 뒤에 {what} 없습니다."));
                None
            }
        }
    }
    while let Some(a) = args.next() {
        if a.starts_with("--") {
            let key = a.split_once('=').map_or(a.as_str(), |(k, _)| k).to_string();
            const KNOWN: [&str; 9] = ["--mcp", "--mcp-standalone", "--mcp-sandbox", "--allow-write", "--out", "--auto-bim", "--live-cli", "--demo", "--screenshot"];
            if KNOWN.contains(&key.as_str()) {
                if seen.contains(&key) {
                    c.repeated.push(key.clone());
                } else {
                    seen.push(key.clone());
                }
            }
        }
        if a == "--mcp" {
            c.mcp_mode = true;
        } else if a == "--mcp-standalone" {
            c.mcp_standalone = true;
        } else if a == "--mcp-sandbox" {
            c.mcp_sandbox = next_value(&mut args, "--mcp-sandbox", "프로젝트 파일이", &mut c.bad).map(Into::into);
            if c.mcp_sandbox.is_none() {
                // still a sandbox run: never a window
                c.mcp_mode = true;
            }
        } else if let Some(p) = a.strip_prefix("--mcp-sandbox=") {
            c.mcp_sandbox = value(Some(p.to_string()), "--mcp-sandbox=", "프로젝트 파일이", &mut c.bad).map(Into::into);
            if c.mcp_sandbox.is_none() {
                c.mcp_mode = true;
            }
        } else if a == "--allow-write" {
            c.mcp_allow_write = true;
            c.console_only.push(a);
        } else if a == "--out" {
            // brief-23: no value, or an option where the folder goes
            c.out_path = next_value(&mut args, "--out", "출력 폴더가", &mut c.bad).map(Into::into);
            c.console_only.push(a);
        } else if let Some(p) = a.strip_prefix("--out=") {
            c.out_path = value(Some(p.to_string()), "--out=", "출력 폴더가", &mut c.bad).map(Into::into);
            c.console_only.push("--out".into());
        } else if a == "--auto-bim" {
            c.auto_bim_flag = true;
            // a value that is an option is read as the next option
            if args.peek().is_some_and(|p| !p.starts_with("--")) {
                // files-6: an empty path is no brief
                c.auto_bim_brief = args.next().filter(|p| !p.is_empty()).map(Into::into);
            }
        } else if let Some(p) = a.strip_prefix("--auto-bim=") {
            c.auto_bim_flag = true;
            if !p.is_empty() {
                c.auto_bim_brief = Some(p.into());
            }
        } else if a == "--live-cli" || a.starts_with("--live-cli=") {
            c.live_cli = true;
            c.provider=Some(a.strip_prefix("--live-cli=").unwrap_or("").to_string());
            c.console_only.push(a);
        } else if a == "--demo" {
            // scripted walkthrough, only used together with --screenshot
            c.demo = Some("draw".into());
        } else if let Some(name) = a.strip_prefix("--demo=") {
            c.demo = Some(name.to_string());
        } else if a == "--screenshot" {
            // files-2: the next option is not taken as the picture's file
            if args.peek().is_some_and(|p| !p.starts_with("--")) {
                c.shot = args.next().map(Into::into);
            }
        } else if let Some(p) = a.strip_prefix("--screenshot=") {
            c.shot = Some(p.into());
        } else if !a.starts_with("--") {
            if let Some(f) = c.open_file.replace(a.into()) {
                c.extra.push(f.to_string_lossy().to_string());
            }
        } else {
            c.unknown.push(a);
        }
    }
    c
}

/// A valid file argument is already the open document, without a load step.
#[cfg(not(target_arch = "wasm32"))]
fn open_server(open_file: Option<std::path::PathBuf>) -> Result<mcp::McpServer, String> {
    let Some(path) = open_file else {
        return Ok(mcp::McpServer::new(model::Project::blank()));
    };
    let data = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut srv = mcp::McpServer::new(model::read_project(&data)?);
    srv.file = Some(path);
    Ok(srv)
}

#[cfg(all(test,not(target_arch = "wasm32")))]
fn standalone_mcp(file: Option<std::path::PathBuf>) -> mcp::McpServer {
    open_server(file).expect("valid test project")
}

/// `--mcp` usage text (stderr).
#[cfg(not(target_arch = "wasm32"))]
const MCP_USAGE: &str = "사용법: bom_like_plan --mcp [--mcp-standalone] [프로젝트 파일]\n       bom_like_plan --mcp-sandbox <프로젝트 파일> [--allow-write] [--out <저장할 파일>]";

/// cli-13: a line on stderr that does not stop the program when stderr is closed.
#[cfg(not(target_arch = "wasm32"))]
fn tell(s: &str) {
    use std::io::Write;
    let _ = writeln!(std::io::stderr(), "{s}");
}

#[cfg(not(target_arch = "wasm32"))]
fn main() -> eframe::Result<()> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if args.len() == 1 && (args[0] == "--help" || args[0] == "--version") {
        #[cfg(windows)] console::attach_parent();
        println!("PlanBOM {}",env!("CARGO_PKG_VERSION"));
        if args[0] == "--help" { println!("{MCP_USAGE}\n{}\n--mcp-standalone [file]",autobim::AUTO_BIM_USAGE); }
        return Ok(());
    }
    let cli = parse_args_os(args);
    let console = cli.console_mode();
    let runnable = cli.runnable();
    let CliArgs { shot, open_file, mut demo, mcp_mode, mcp_standalone, mcp_sandbox, mcp_allow_write, out_path, auto_bim_brief, live_cli, provider,auto_bim_flag, unknown, bad, extra, repeated, unreadable, console_only } = cli;
    let usage = if auto_bim_flag { autobim::AUTO_BIM_USAGE } else { MCP_USAGE };

    #[cfg(windows)]
    if console || !unreadable.is_empty() {
        console::attach_parent();
    }
    // 3.3 (files-5): an argument that is not valid text
    if !unreadable.is_empty() {
        let at: Vec<String> = unreadable.iter().map(|i| format!("{i}번째")).collect();
        tell(&format!("읽을 수 없는 글자가 든 인자가 있습니다 ({}): 실행하지 않습니다.", at.join(", ")));
        std::process::exit(1);
    }
    // cli-10: an option given twice is not silently dropped (files-6: with the usage of
    // the mode asked for)
    if console && !repeated.is_empty() {
        tell(&format!("같은 옵션을 두 번 주었습니다: {}\n{usage}", repeated.join(", ")));
        std::process::exit(1);
    }
    if console {
        if !runnable && !unknown.is_empty() {
            tell(&format!("모르는 옵션 {}입니다.",unknown.join(", ")));
        }
        let mut mismatch = false;
        for (bad, option, partner) in [
            (live_cli && !auto_bim_flag, "--live-cli", "--auto-bim"),
            (mcp_allow_write && (mcp_sandbox.is_none() || auto_bim_flag), "--allow-write", "--mcp-sandbox"),
            (out_path.is_some() && !auto_bim_flag && mcp_sandbox.is_none() && runnable, "--out", "--auto-bim 또는 --mcp-sandbox"),
        ] {
            if bad {
                tell(&format!("{option}은 {partner}와 함께 씁니다."));
                mismatch = true;
            }
        }
        if mismatch { std::process::exit(1); }
    }
    // 3.3 (files-2): a console option with nothing to run never opens the window
    if console && !runnable {
        let m = bad.clone().unwrap_or_else(|| format!("{}은 --auto-bim이나 --mcp-sandbox와 함께 씁니다.", console_only.join(", ")));
        tell(&format!("{m}\n{}\n{MCP_USAGE}", autobim::AUTO_BIM_USAGE));
        std::process::exit(1);
    }
    if console && !auto_bim_flag {
        if let Some(m) = &bad {
            tell(&format!("{m}\n{}", MCP_USAGE));
            std::process::exit(1);
        }
    }

    if auto_bim_flag && auto_bim_brief.is_none() {
        tell(&format!("--auto-bim 뒤에 브리프 파일이 없습니다.\n{}", autobim::AUTO_BIM_USAGE));
        std::process::exit(1);
    }

    if let Some(brief_path) = auto_bim_brief {
        if let Some(m) = bad {
            tell(&format!("{m}\n{}", autobim::AUTO_BIM_USAGE));
            std::process::exit(1);
        }
        for u in &unknown {
            tell(&format!("[autobim] 모르는 옵션 {u}은 무시했습니다."));
        }
        // brief-23: arguments left over are not used
        for u in extra.iter().chain(open_file.iter().map(|f| f.to_string_lossy().to_string()).collect::<Vec<_>>().iter()) {
            tell(&format!("[autobim] 남는 인자 {u}은 무시했습니다."));
        }
        let dir = out_path.unwrap_or_else(|| std::path::PathBuf::from("autobim-out"));
        let code = match autobim::run_named_cli(
            &brief_path.to_string_lossy(),
            &dir.to_string_lossy(),
            provider.as_deref(),
        ) {
            Ok(c) => c,
            Err(e) => {
                tell(&format!("Auto-BIM CLI error: {e}"));
                1
            }
        };
        std::process::exit(code);
    }

    if mcp_sandbox.is_some() || mcp_mode || mcp_standalone {
        let fail = |m: String| -> ! { tell(&format!("MCP: {m}")); std::process::exit(1) };
        if !unknown.is_empty() || !extra.is_empty() || shot.is_some() || demo.is_some()
            || (mcp_sandbox.is_some() && (open_file.is_some() || mcp_mode || mcp_standalone)) {
            fail(format!("MCP 옵션을 확인하세요. {} {}",unknown.join(" "),extra.join(" ")));
        }
        if mcp_mode && open_file.is_none() && !mcp_standalone {
            if let Some(res) = mcp::try_run_bridged_stdio() {
                if let Err(e) = res { fail(format!("bridge error: {e}")); }
                return Ok(());
            }
            tell(mcp::NO_WINDOW);
        }
        let sandbox = mcp_sandbox.is_some();
        let mut srv = open_server(mcp_sandbox.or(open_file)).unwrap_or_else(|e| fail(e));
        srv.sandbox_mode = sandbox;
        srv.sandbox_allow_write = !sandbox || mcp_allow_write;
        srv.out = out_path;
        if let Err(e) = srv.run_stdio() { fail(e.to_string()); }
        return Ok(());
    }

    let mut viewport = egui::ViewportBuilder::default()
        .with_title("PlanBOM")
        .with_inner_size([1600.0, 900.0])
        .with_min_inner_size([900.0, 560.0]);
    if shot.is_some() {
        viewport = viewport.with_active(false);
        #[cfg(windows)]
        {
            viewport = viewport.with_window_level(egui::WindowLevel::AlwaysOnBottom);
        }
    }

    if shot.is_none() {
        demo = None;
    }

    let run = |renderer: eframe::Renderer, shot: Option<std::path::PathBuf>, open_file: Option<std::path::PathBuf>, demo: Option<String>| {
        #[allow(unused_mut)]
        let mut options = eframe::NativeOptions { viewport: viewport.clone(), renderer, ..Default::default() };
        // Direct3D 12 on Windows (WGPU_BACKEND can still pick another)
        #[cfg(windows)]
        if renderer == eframe::Renderer::Wgpu {
            let mut setup = eframe::egui_wgpu::WgpuSetupCreateNew::default();
            setup.instance_descriptor.backends = eframe::wgpu::Backends::from_env().unwrap_or(eframe::wgpu::Backends::DX12);
            // Buffers as large as the card takes (Direct3D 12: 2 GB), not wgpu's usual 256 MB: a
            // frame with very much to draw is then slow instead of stopping the program.
            let dflt = setup.device_descriptor.clone();
            setup.device_descriptor = std::sync::Arc::new(move |adapter| {
                let mut d = dflt(adapter);
                d.required_limits.max_buffer_size = d.required_limits.max_buffer_size.max(adapter.limits().max_buffer_size);
                d
            });
            options.wgpu_options.wgpu_setup = setup.into();
        }
        #[cfg(target_os = "macos")]
        if shot.is_some() {
            options.event_loop_builder = Some(Box::new(|b| {
                use eframe::egui_winit::winit::platform::macos::EventLoopBuilderExtMacOS;
                b.with_activate_ignoring_other_apps(false);
            }));
        }
        eframe::run_native("PlanBOM", options, Box::new(move |cc| Ok(Box::new(app::App::new(cc, shot, open_file, demo)))))
    };

    // Draw with wgpu: the OpenGL window stayed blank (white) on some graphics drivers.
    // If wgpu can't start, use OpenGL. PLANBOM_RENDERER=gl picks OpenGL directly.
    let want_gl = std::env::var("PLANBOM_RENDERER").is_ok_and(|v| v.eq_ignore_ascii_case("gl") || v.eq_ignore_ascii_case("opengl"));
    if !want_gl {
        match run(eframe::Renderer::Wgpu, shot.clone(), open_file.clone(), demo.clone()) {
            Err(eframe::Error::Wgpu(e)) => eprintln!("wgpu could not start ({e}); drawing with OpenGL instead"),
            other => return other,
        }
    }
    run(eframe::Renderer::Glow, shot, open_file, demo)
}

/// brief-14: the release exe is a window program, so a console it is started from shows
/// none of its text. `--auto-bim` and the `--mcp` modes join the parent console; joining
/// replaces all three handles, so a file or pipe handle is put back afterwards.
#[cfg(windows)]
mod console {
    use std::ffi::c_void;
    type Handle = *mut c_void;
    const ATTACH_PARENT_PROCESS: u32 = u32::MAX;
    const STD_INPUT_HANDLE: u32 = -10i32 as u32;
    const STD_OUTPUT_HANDLE: u32 = -11i32 as u32;
    const STD_ERROR_HANDLE: u32 = -12i32 as u32;
    const GENERIC_READ: u32 = 0x8000_0000;
    const GENERIC_WRITE: u32 = 0x4000_0000;
    const FILE_SHARE_READ: u32 = 1;
    const FILE_SHARE_WRITE: u32 = 2;
    const OPEN_EXISTING: u32 = 3;
    const FILE_TYPE_UNKNOWN: u32 = 0;

    #[link(name = "kernel32")]
    extern "system" {
        fn AttachConsole(pid: u32) -> i32;
        fn GetStdHandle(which: u32) -> Handle;
        fn SetStdHandle(which: u32, h: Handle) -> i32;
        fn GetFileType(h: Handle) -> u32;
        fn CreateFileW(name: *const u16, access: u32, share: u32, security: *mut c_void, disposition: u32, flags: u32, template: Handle) -> Handle;
    }

    fn usable(h: Handle) -> bool {
        // SAFETY: GetFileType only reads the handle value; a bad handle gives 0
        !h.is_null() && h as isize != -1 && unsafe { GetFileType(h) } != FILE_TYPE_UNKNOWN
    }

    fn open(name: &str) -> Option<Handle> {
        let name: Vec<u16> = name.encode_utf16().chain(Some(0)).collect();
        // SAFETY: a NUL-terminated name and null optional arguments
        let h = unsafe { CreateFileW(name.as_ptr(), GENERIC_READ | GENERIC_WRITE, FILE_SHARE_READ | FILE_SHARE_WRITE, std::ptr::null_mut(), OPEN_EXISTING, 0, std::ptr::null_mut()) };
        (!h.is_null() && h as isize != -1).then_some(h)
    }

    /// cli-0: a GUI-subsystem exe started from a console has no standard handles
    /// unless they are redirected. `AttachConsole` replaces all three with console
    /// handles, so the ones that worked before (a file, a pipe) are saved first and put
    /// back; only the ones that did not work go to the console.
    pub fn attach_parent() {
        // SAFETY: plain Win32 calls with valid arguments; handles are checked before use
        unsafe {
            let kept = [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE].map(|w| (w, GetStdHandle(w)));
            if kept.iter().all(|(_, h)| usable(*h)) {
                return;
            }
            if AttachConsole(ATTACH_PARENT_PROCESS) == 0 {
                return;
            }
            let out = open("CONOUT$");
            let inp = open("CONIN$");
            for (which, h) in kept {
                let put = if usable(h) {
                    Some(h)
                } else if which == STD_INPUT_HANDLE {
                    inp
                } else {
                    out
                };
                if let Some(p) = put {
                    SetStdHandle(which, p);
                }
            }
        }
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod cli_tests {
    use super::*;

    fn p(a: &[&str]) -> CliArgs {
        parse_args(a.iter().map(|s| s.to_string()).collect())
    }

    /// cli-8, cli-10, cli-11: the command line without running anything.
    #[test]
    fn parse_args_reads_and_reports() {
        for flag in ["--allow-write","--out=x","--live-cli","--mcp-standalone","--mcp-sandbox="] {
            assert!(p(&[flag]).console_mode(),"{flag}");
        }
        let c = p(&["--auto-bim", "b.json", "--out", "o"]);
        assert_eq!(c.auto_bim_brief, Some("b.json".into()));
        assert_eq!(c.out_path, Some("o".into()));
        assert!(c.console_mode() && c.bad.is_none() && c.repeated.is_empty());
        // --out with an option or nothing where the folder goes
        assert_eq!(p(&["--auto-bim", "b.json", "--out", "--verbose"]).bad.as_deref(), Some("--out 뒤에 출력 폴더가 아니라 --verbose이 있습니다."));
        assert_eq!(p(&["--auto-bim", "b.json", "--out"]).bad.as_deref(), Some("--out 뒤에 출력 폴더가 없습니다."));
        assert_eq!(p(&["--auto-bim", "b.json", "--out", ""]).bad.as_deref(), Some("--out 뒤에 출력 폴더가 없습니다."));
        assert_eq!(p(&["--auto-bim", "b.json", "--out="]).bad.as_deref(), Some("--out= 뒤에 출력 폴더가 없습니다."));
        // an option given twice
        assert_eq!(p(&["--auto-bim", "ok.json", "--out", "dA", "--out", "dB"]).repeated, vec!["--out".to_string()]);
        assert_eq!(p(&["--auto-bim", "bad.json", "--auto-bim", "ok.json"]).repeated, vec!["--auto-bim".to_string()]);
        assert_eq!(p(&["--auto-bim", "ok.json", "--auto-bim"]).repeated, vec!["--auto-bim".to_string()]);
        assert_eq!(p(&["--out=a", "--out", "b", "--auto-bim", "x"]).repeated, vec!["--out".to_string()]);
        // the brief is not taken from the next option
        let c = p(&["--auto-bim", "--live-cli"]);
        assert!(c.auto_bim_flag && c.auto_bim_brief.is_none() && c.live_cli);
        // unknown options and arguments left over
        let c = p(&["--auto-bim", "b.json", "x", "y", "--foo"]);
        assert_eq!(c.unknown, vec!["--foo".to_string()]);
        assert_eq!(c.open_file, Some("y".into()));
        assert_eq!(c.extra, vec!["x".to_string()]);
        // --mcp-sandbox without a file is still a console run, and an error
        let c = p(&["--mcp-sandbox"]);
        assert!(c.console_mode() && c.mcp_sandbox.is_none());
        assert_eq!(c.bad.as_deref(), Some("--mcp-sandbox 뒤에 프로젝트 파일이 없습니다."));
        // a plain file opens the window
        let c = p(&["model.planbom"]);
        assert!(!c.console_mode() && c.open_file == Some("model.planbom".into()));
        // 3.3 (files-2): the next option is never taken as a value
        let c = p(&["--out", "--auto-bim", "ok.json"]);
        assert!(c.auto_bim_flag && c.console_mode() && c.out_path.is_none() && c.open_file.is_none());
        assert_eq!(c.auto_bim_brief, Some("ok.json".into()));
        assert_eq!(c.bad.as_deref(), Some("--out 뒤에 출력 폴더가 아니라 --auto-bim이 있습니다."));
        let c = p(&["--out", "--mcp-sandbox", "p.planbom"]);
        assert_eq!(c.mcp_sandbox, Some("p.planbom".into()));
        let c = p(&["--screenshot", "--auto-bim", "ok.json"]);
        assert!(c.auto_bim_flag && c.shot.is_none() && c.auto_bim_brief == Some("ok.json".into()));
        // a console option alone is a console run that cannot run
        let c = p(&["--out", "x"]);
        assert!(c.console_mode() && !c.runnable());
        // files-6: an empty brief path is no brief
        assert!(p(&["--auto-bim", ""]).auto_bim_brief.is_none());
        // files-5: an argument that is not text
        #[cfg(windows)]
        {
            use std::os::windows::ffi::OsStringExt;
            let c = parse_args_os(vec!["--auto-bim".into(), std::ffi::OsString::from_wide(&[0x62, 0xD800])]);
            assert_eq!(c.unreadable, vec![2]);
        }
    }
}

#[cfg(test)]
mod engineering_tests;

#[cfg(test)]
mod stage4b_tests;
