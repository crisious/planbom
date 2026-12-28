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
mod cad;
mod cadqty;
mod clash;
mod convert;
mod demo;
mod demo_coord;
mod demo_drawings;
mod demo_nwd;
mod drawcheck;
mod dxfout;
mod examples;
mod fabspool;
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
mod pdfplot;
mod planscript;
mod stepout;
mod raster;
mod options;
mod panels;
mod parts;
mod plan;
mod platform;
mod revdiff;
mod ribbon;
mod sample;
mod schedule;
mod start;
mod tags;
mod theme;
mod underlay;
mod view3d;
mod ziputil;

#[cfg(not(target_arch = "wasm32"))]
use eframe::egui;

/// Web page entry: start the app on the page's canvas.
#[cfg(target_arch = "wasm32")]
fn main() {
    use wasm_bindgen::JsCast as _;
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

#[cfg(not(target_arch = "wasm32"))]
fn main() -> eframe::Result<()> {
    let mut shot: Option<std::path::PathBuf> = None;
    let mut open_file: Option<std::path::PathBuf> = None;
    let mut demo: Option<String> = None;
    let mut mcp_mode = false;
    let mut mcp_standalone = false;
    let mut mcp_sandbox: Option<std::path::PathBuf> = None;
    let mut mcp_allow_write = false;
    let mut out_path: Option<std::path::PathBuf> = None;
    let mut auto_bim_brief: Option<std::path::PathBuf> = None;
    let mut live_cli = false;
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        if a == "--mcp" {
            mcp_mode = true;
        } else if a == "--mcp-standalone" {
            mcp_standalone = true;
        } else if a == "--mcp-sandbox" {
            if let Some(p) = args.next() {
                mcp_sandbox = Some(p.into());
            }
        } else if let Some(p) = a.strip_prefix("--mcp-sandbox=") {
            mcp_sandbox = Some(p.into());
        } else if a == "--allow-write" {
            mcp_allow_write = true;
        } else if a == "--out" {
            if let Some(p) = args.next() {
                out_path = Some(p.into());
            }
        } else if let Some(p) = a.strip_prefix("--out=") {
            out_path = Some(p.into());
        } else if a == "--auto-bim" {
            if let Some(p) = args.next() {
                auto_bim_brief = Some(p.into());
            }
        } else if let Some(p) = a.strip_prefix("--auto-bim=") {
            auto_bim_brief = Some(p.into());
        } else if a == "--live-cli" {
            live_cli = true;
        } else if a == "--demo" {
            // scripted walkthrough, only used together with --screenshot
            demo = Some("draw".into());
        } else if let Some(name) = a.strip_prefix("--demo=") {
            demo = Some(name.to_string());
        } else if a == "--screenshot" {
            if let Some(p) = args.next() {
                shot = Some(p.into());
            }
        } else if let Some(p) = a.strip_prefix("--screenshot=") {
            shot = Some(p.into());
        } else if !a.starts_with("--") {
            open_file = Some(a.into());
        }
    }

    if let Some(brief_path) = auto_bim_brief {
        let dir = out_path.unwrap_or_else(|| std::path::PathBuf::from("autobim-out"));
        let code = match autobim::run_headless_auto_bim_cli_opts(
            &brief_path.to_string_lossy(),
            &dir.to_string_lossy(),
            live_cli,
        ) {
            Ok(c) => c,
            Err(e) => {
                eprintln!("Auto-BIM CLI error: {e}");
                2
            }
        };
        std::process::exit(code);
    }

    if let Some(snapshot_path) = mcp_sandbox {
        let proj = std::fs::read_to_string(&snapshot_path)
            .ok()
            .and_then(|s| serde_json::from_str::<model::Project>(&s).ok())
            .unwrap_or_else(model::Project::blank);
        let mut srv = mcp::McpServer::new_sandbox(proj, mcp_allow_write);
        if let Err(e) = srv.run_stdio() {
            eprintln!("MCP sandbox error: {e}");
        }
        if let Some(out) = out_path {
            if let Ok(json) = serde_json::to_string_pretty(&srv.proj) {
                if let Err(e) = std::fs::write(&out, json) {
                    eprintln!("MCP sandbox write error ({}): {e}", out.display());
                }
            }
        }
        return Ok(());
    }

    if mcp_mode {
        if open_file.is_none() && !mcp_standalone {
            if let Some(res) = mcp::try_run_bridged_stdio() {
                if let Err(e) = res {
                    eprintln!("MCP bridge error: {e}");
                }
                return Ok(());
            }
        }
        let proj = if let Some(path) = open_file {
            std::fs::read_to_string(&path)
                .ok()
                .and_then(|s| serde_json::from_str::<model::Project>(&s).ok())
                .unwrap_or_else(model::Project::blank)
        } else {
            sample::sample_project()
        };
        let mut srv = mcp::McpServer::new(proj);
        if let Err(e) = srv.run_stdio() {
            eprintln!("MCP server error: {e}");
        }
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
