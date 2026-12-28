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

### Wave 3 Features (Korean Cost Estimation, OpenBIM, MEP Engineering & Raster Diff)

- **Korean 3-Way Unit Price & C3R Estimation (`kestimate`)**: Computes material/labor/expense unit prices, high-elevation surcharges, simultaneous insulation/painting/sleeve takeoffs, summary cost sheets, and C3R XML/CSV exports.
- **OpenBIM `IFC4` I/O & `BCF 2.1` Clash Reporting (`openbim`)**: Pure Rust `IFC4` (`.ifc`) export/import round-trip with `Qto_*` quantities, plus `BCF 2.1` (`.bcfzip`) issue packages with embedded offscreen PNG snapshots.
- **Hydronics, Cable Tray & Auto-Crossing/Riser/BWO (`mepeng`)**: Hazen-Williams pipe friction/sizing with auto-apply, cable tray 60% fill warning and voltage-drop checks, clash detour (`AUTOCROSS`), vertical risers (`RISER`), and wall penetration openings (`BWO`).
- **PNG Underlay, Symbol Recognition & Revision Diff (`revdiff`)**: PNG raster underlay decoding with 2-point scale calibration, NCC/NMS template symbol auto-placement, and old/new project VE revision comparison.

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

## Wave 4 Autonomous BIM Design & Verification

- **Autonomous BIM Studio**: Closed-loop UI integrating Claude, Codex, and Antigravity CLIs for drafting, repair, and visual audit (with deterministic offline fallback)
- **7 BIM Quality Gates**: 0–100 scorecard covering spatial integrity, MEP connectivity, 3D clashes, duct airflow, hydronics, cable tray/BWO, and IFC4 round-trip/budget
- **High-level PlanScript Macros**: `ZONE_FLOOR`, `AUTO_TERMINALS`, `AUTO_MEP_SYSTEM`, `AUTO_SLEEVES`
- **Sandbox MCP & Batch CLI**: `--mcp-sandbox <dir>` isolated bridge and `--auto-bim <brief.json> --out <dir>` headless 9-file deliverable generator

## Wave 5 Grade-A Autonomous BIM & Delivery Bundle

- **Vector PDF Construction Drawings & Schematics (`src/pdfplot.rs`)**: Pure-Rust PDF 1.4 vector engine generating multi-page sheets (plans, schematics, schedules, legends)
- **Spool / Fire / Seismic Takeoff & C3R (`src/fabspool.rs`, `src/kestimate.rs`)**: Standard-length cut splitting, fittings, `spool-schedule.csv`, fire dampers (FD), and seismic bracing unit prices
- **NWD/IFC Tie-In & Link Clash Verification**: Obstacle-avoiding Tie-In auto-routing against reference models and Gate 3 zero-link-clash validation
- **Grade-A Multi-Level Autonomous BIM (`--auto-bim`)**: Automated `AUTOSIZE DUCT`/tray voltage-drop remediation, `agent-trace.jsonl` audit trace, and single `delivery-package.zip` bundling

## Wave 6 Construction Drawings, Engineering & 4D/OpenBIM Enhancements

- **Pure-Rust Korean Vector PDF & Fabrication Sheets (`src/pdfplot.rs`, `src/fabspool.rs`)**: Korean vector outline fallback, section/elevation views, mechanical room details, and spool isometric sheets (`spool_iso`)
- **27 Built-in MCP Tools (`src/mcp.rs`)**: Adds 9 tools for PDF plotting, spool analysis, C3R XML, IFC4/BCF, Tie-In routing, multi-story shafts, revision diffs, and delivery ZIP bundling
- **Critical Index Run Engineering (`src/mepeng.rs`, `src/airflow.rs`)**: Automatic ESP/TDH sizing, balancing valve (`BV`/`PICV`) recommendations, and duct NC acoustic checks
- **IFC4 Port Topology & Revision VE Diff (`src/openbim.rs`, `src/revdiff.rs`)**: `IFCDISTRIBUTIONPORT`, `IFCRELCONNECTSPORTS`, and `Pset_PlanBOM_MEP` round-trip plus VE cost delta (`delta_krw`) reporting
- **4D Schedule & Specialty Presets (`src/kestimate.rs`, `src/autobim.rs`)**: `schedule-4d.csv` (durations, person-days, spool lead times), `DataCenterN1`/`HospitalClean` presets, and the **13-file + ZIP** delivery bundle

## Wave 7 Engineering, Code Compliance, OpenBIM & 3D Visualization

- **HVAC Load, Embodied Carbon & TAB Sheet (`hvacload`)**: Back-calculates `CMH`/`LPM` from ASHRAE room cooling/heating loads (`W/m2`), aggregates embodied carbon (`kgCO2e`) using ICE DB factors, and exports Korean Mechanical Equipment Act TAB balancing sheets (`tab-balancing-sheet.csv`).
- **KEC 232.3.9 Panel Schedule & Vector PDF SLD (`kecpanel`, `pdfplot`)**: Checks cumulative feeder/branch voltage drop, sizes `MCCB`/`ELCB` breakers (`AT/AF`) and cables (`panel-schedule.csv`), and appends vector PDF single-line diagram (SLD) sheets.
- **NFPC 103 Sprinkler Hydraulics & Hunter FU/DFU (`nfpc`, `mepeng`)**: Verifies most-remote sprinkler end pressure (`>= 0.1 MPa`) and flow (`>= 80 L/min`), and computes `Hunter FU`/`DFU` peak fixture flow (`LPM`).
- **COBie 2.4 Export & BCF 2.1 Import (`openbim`, `ziputil`)**: Exports COBie 2.4 8 required sheets (`cobie-2.4.json`) and imports external `.bcfzip` issue packages (`import_bcf_zip`) in pure Rust.
- **3D `Section Box` & Engineering Heatmap (`view3d`)**: Adds XYZ section-box clipping and color heatmap overlays for velocity, pressure loss, voltage drop, cost, and embodied carbon.
- **33 MCP Tools & 16-File + ZIP Delivery (`mcp`, `autobim`)**: Expands the built-in MCP server to 33 tools and outputs 16 delivery files bundled into `delivery-package.zip` (16 entries).
