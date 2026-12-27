# PlanBOM

[한국어](README.md) · **English** · [中文](README.zh-CN.md) · [日本語](README.ja.md)

**Architectural & MEP 2D/3D Drafting and Bill of Materials (BOM) Takeoff Tool**

A design assistant that lets you draft walls, ducts, piping, and electrical equipment with synchronized 2D plan and 3D isometric views, then instantly generate a Bill of Materials (BOM) with accessories and cost summaries straight from the model. Supports both a zero-install single-file HTML web edition and a Direct3D 12 Windows native app.

[Quick Start](#quick-start) · [Design & BOM Workflow](#design-and-bom-workflow) · [Building from Source](#building-from-source) · [Structure & License](#structure-and-license)

![PlanBOM workspace showing the top ribbon toolbar, left properties and project browser panel, center 3D isometric MEP view, and right 1F HVAC floor plan side by side.](docs/screenshot.png)

## Quick Start

- **Single-File Browser Edition (No Install Needed)**: Download [`web/PlanBOM.html`](web/PlanBOM.html) (Download raw file) and double-click it to open directly in your browser—no internet connection or local server required.
- **Windows Desktop Edition**: Follow [Building from Source](#building-from-source) below to build the native `wgpu` executable (Direct3D 12, with OpenGL fallback where supported by drivers).

## Design and BOM Workflow

1. **Import CAD underlays and draft architectural/MEP elements.** Load DWG/DXF drawings—including legacy CP949 Korean encodings—as underlays, and place walls, doors, windows, columns, ducts, pipes, cable trays, and lighting via the ribbon or shortcuts (`WA` Wall, `DT` Duct, `PI` Pipe, `AT` Air Terminal, `ME` Equipment, `DI` Dimension).
2. **Cross-check dimensions and parts across side-by-side 2D and 3D views.** Switch per-floor view scales and levels of detail from the Project Browser and Properties panel, and model parametric 3D parts for export to `STL` / `OBJ` / `glTF`.
3. **Generate BOM and cost summaries automatically and export to CSV.** Even without any external AI connection, the app derives a draft BOM—including hangers, insulation, dampers, valves, and unit costs—plus duct, pipe, and fitting schedules directly from your drafted model.

### Optional AI BOM Draft Assistant

Enable AI drafting in Settings and verify your Anthropic Claude API key to receive an enriched BOM draft generated solely from your item, specification, and quantity summary. Full source drawings are never transmitted, and the API key is saved locally on your PC only if you opt to store it.

### AI CAD, Auto-Routing, STEP Export & MCP

- **Multi-AI CLI Automation**: Connect locally installed Claude, Codex, and Antigravity CLIs for role-split workflows and cross-verification.
- **`PlanScript` Console & AI Copilot**: Run commands and view live echo for manual drafting/array actions in the bottom console; use the Text-to-MEP AI Copilot with 2D/3D ghost previews and viewport selection context.
- **Built-in MCP Server (`--mcp`)**: Auto-bridges to a running desktop GUI over loopback (or runs headless with `--mcp-standalone`), exposing `get_selection`, `select_elements`, `export_planscript`, and `export_step`.
- **Sheet-Metal BOM, Auto-Routing & STEP Export**: Includes duct sheet-metal gauge BOM takeoff, obstacle-avoiding orthogonal auto-routing (`ROUTE` / `AUTOROUTE` / `AUTOSIZE`), and pure Rust ISO 10303-21 `STEP` (`.step`) 3D CAD export on both desktop and WebAssembly.

## Building from Source

Build from the repository root with the [Rust](https://rustup.rs) toolchain (Edition 2021):

```powershell
cargo build --release
.\target\release\bom_like_plan.exe
```

Steps for repackaging the single-file WebAssembly web edition (`web/PlanBOM.html`) are documented in [`web/README.md`](web/README.md).

## Structure and License

- [`src/`](src/): `eframe` / `egui` ribbon UI, 2D plan and 3D isometric renderers, DWG/DXF parser, and rule-based + Claude-assisted BOM takeoff engine
- [`web/`](web/): Offline single-file bundle embedding WebAssembly ([`web/PlanBOM.html`](web/PlanBOM.html)) and web packaging scripts
- [`assets/fonts/`](assets/fonts/): NanumGothic font for Korean/English UI toggle (`한/EN`) and drawing annotations — distributed under the SIL Open Font License 1.1 ([`assets/fonts/OFL.txt`](assets/fonts/OFL.txt)).
