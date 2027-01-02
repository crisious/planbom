# PlanBOM

[한국어](README.md) · **English** · [中文](README.zh-CN.md) · [日本語](README.ja.md)

**Architectural & MEP 2D/3D Drafting and Bill of Materials (BOM) Takeoff Tool**

A design assistant that lets you draft walls, ducts, piping, and electrical equipment with synchronized 2D plan and 3D isometric views, then instantly generate a Bill of Materials (BOM) with accessories and cost summaries straight from the model. Supports both a zero-install single-file HTML web edition and a Direct3D 12 Windows native app.

[Quick Start](#quick-start) · [Design & BOM Workflow](#design-and-bom-workflow) · [Building from Source](#building-from-source) · [Continuing on Another PC](#continuing-on-another-pc) · [Structure & License](#structure-and-license)

![PlanBOM workspace showing the top ribbon toolbar, left properties and project browser panel, center 3D isometric MEP view, and right 1F HVAC floor plan side by side.](docs/screenshot.png)

## Quick Start

- **Single-File Browser Edition (No Install Needed)**: Download [`web/PlanBOM.html`](web/PlanBOM.html) (Download raw file) and double-click it to open directly in your browser—no internet connection or local server required.
- **Windows Desktop Edition**: Follow [Building from Source](#building-from-source) below to build the native `wgpu` executable (Direct3D 12, with OpenGL fallback where supported by drivers).

## Design and BOM Workflow

1. **Import CAD underlays and draft architectural/MEP elements.** Load DWG/DXF drawings—including legacy CP949 Korean encodings—as underlays, and place walls, doors, windows, columns, ducts, pipes, cable trays, and lighting via the ribbon or shortcuts (`WA` Wall, `DT` Duct, `PI` Pipe, `AT` Air Terminal, `ME` Equipment, `DI` Dimension).
2. **Cross-check dimensions and parts across side-by-side 2D and 3D views.** Switch per-floor view scales and levels of detail from the Project Browser and Properties panel, and model parametric 3D parts for export to `STL` / `OBJ` / `glTF`.
3. **Generate BOM and cost summaries automatically and export to CSV.** Even without any external AI connection, the app derives a draft BOM—including hangers, insulation, dampers, valves, and unit costs—plus duct, pipe, and fitting schedules directly from your drafted model.

### Optional AI BOM Draft Assistant

Rule drafts always run locally. The separate AI draft button identifies the selected program or Anthropic API. Only reviewed items, specifications and quantities are sent. Measured quantities are retained.

### AI CAD, Auto-Routing, STEP Export & MCP

- **AI programs** are off by default. Review the program, provider, exact message and size before sending. Allow once, remember approval for this project or cancel. Requests may include drawing coordinates and what you type into the copilot.
- **`PlanScript` Console & AI Copilot**: Run commands and view live echo for manual drafting/array actions in the bottom console; use the Text-to-MEP AI Copilot with 2D/3D ghost previews and viewport selection context.
- **MCP** --mcp applies edits to the open window immediately. Use Ctrl+Z to undo. --mcp-standalone uses a separate model.
- **Sheet-Metal BOM, Auto-Routing & STEP Export**: Includes duct sheet-metal gauge BOM takeoff, obstacle-avoiding orthogonal auto-routing (`ROUTE` for ducts and pipes, `AUTOROUTE` for ducts, pipes and trays, `AUTOSIZE`), and pure Rust ISO 10303-21 `STEP` (`.step`) 3D CAD export on both desktop and WebAssembly.

### Wave 3 Features (Korean Cost Estimation, OpenBIM, MEP Engineering & Raster Diff)

- **Korean 3-Way Unit Price & C3R Estimation (`kestimate`)**: Computes material/labor/expense unit prices, high-elevation surcharges, simultaneous insulation/painting/sleeve takeoffs, summary cost sheets, and C3R XML/CSV exports. Fittings are counted once per joint node, split by system and height (on the lowest-ID run at the node), in separate pipe, duct, tray and comm tray lines (`M-FB-P`, `M-FB-D`, `M-FB-T`, `M-FB-TC`); a reducing tee whose branch alone differs gets no extra reducer. Comm trays have their own lines (`E-T-002`, `E-T-VL-C-*`, `E-T-RS-C-*`). Unit prices are examples.
- **OpenBIM `IFC4` I/O & `BCF 2.1` Clash Reporting (`openbim`)**: Pure Rust `IFC4` (`.ifc`) export with `Qto_*` quantities, plus `BCF 2.1` (`.bcfzip`) issue packages. IFC is exported with `Export IFC...` in the OpenBIM window, in the `--auto-bim` delivery bundle and by MCP `export_openbim_ifc4`, and read with `Open IFC...` in the OpenBIM window and MCP `import_ifc` (see [IFC import](#known-limitations)). For each issue with a known place, BCF writes a viewpoint looking at its elements or point (a clash from the clash window looks at the clash box), and score card defects get their measured value and limit as a comment. At most 50 issues are written (more are reported as `BCF 이슈: 전체 n개 중 50개`). Save them with `Score card defects to BCF...` and `Current 3D view to BCF...` in the OpenBIM window and `Save BCF` in the clash window.
- **Hydronics, Cable Tray & Auto-Crossing/Riser/BWO (`mepeng`)**: Hazen-Williams pipe friction/sizing with auto-apply, cable tray 60% fill warning (by cross-section, `단층 포설 미확인`: single-layer laying not checked), a panel connection check and the voltage drop of the KEC circuits on each tray (comm trays: fill is judged only with an `A=` tag, no voltage drop), clash detour (`CROSSING`), vertical risers (`RISER`), and wall penetration openings (`BWO`). Tray risers (`RISER … tray`) are power trays only, and `TIE_IN tray` does not take a comm tray as the main run; when only comm trays are there to join, the result says why nothing was joined. Comm trays have their own rows in the BOM and electrical schedules (`(Communication)`).
- **PNG Underlay, Symbol Recognition & Revision Diff (`revdiff`)**: PNG raster underlay decoding with 2-point scale calibration, NCC/NMS template symbol auto-placement, and old/new project VE revision comparison.

## Building from Source

You need Git, the [Rust](https://rustup.rs) toolchain (Edition 2021, checked with 1.100.1) and the MSVC C++ build tools (the C++ desktop development workload of Visual Studio 2022 Build Tools). Only for rebuilding the web edition you also need the `wasm32-unknown-unknown` target and `wasm-bindgen-cli 0.2.130`. Build from the repository root:

```powershell
cargo build --release
.\target\release\bom_like_plan.exe
```

Steps for repackaging the single-file WebAssembly web edition (`web/PlanBOM.html`) are documented in [`web/README.md`](web/README.md).

## Continuing on Another PC

From cloning to testing (expected: program tests 1,454 passed / 0 failed / 26 ignored, command-line tests 10 passed, NWD tests 33 passed):

```powershell
git clone https://github.com/crisious/planbom.git
cd planbom
rustup target add wasm32-unknown-unknown
cargo build --release
cargo test
powershell -ExecutionPolicy Bypass -File scripts\get-nwd-samples.ps1
$env:NWD_FILES = "$PWD\nwd-samples\files-downloaded-12.txt"
cargo test nwd:: -- --include-ignored
```

- Prerequisites, expected results and times, code map, rules to keep, settled design decisions and remaining work: [`docs/DEVELOPMENT.md`](docs/DEVELOPMENT.md) (Korean)
- Plans and past records: [`docs/plans/README.md`](docs/plans/README.md) (Korean)
- Current state: `2380cc4` (2027-01-02) fixed the 93 problems found in the Wave 7 review. Desktop and web builds have 0 warnings. The 50-storey automatic design still fails with 10 pipe clashes, and the electrical and fire-protection table values have not been checked against the source texts.

## Structure and License

- [`src/`](src/): `eframe` / `egui` ribbon UI, 2D plan and 3D isometric renderers, DWG/DXF parser, and rule-based BOM takeoff engine with an optional AI draft (Claude, Codex or Antigravity CLI, or the Anthropic API)
- [`web/`](web/): Offline single-file bundle embedding WebAssembly ([`web/PlanBOM.html`](web/PlanBOM.html)) and web packaging scripts
- [`assets/fonts/`](assets/fonts/): NanumGothic font for Korean/English UI toggle (`한/EN`) and drawing annotations — distributed under the SIL Open Font License 1.1 ([`assets/fonts/OFL.txt`](assets/fonts/OFL.txt)).
- [`docs/`](docs/): development guide ([`docs/DEVELOPMENT.md`](docs/DEVELOPMENT.md)), plans and past records ([`docs/plans/`](docs/plans/)), reference specs ([`docs/reference/`](docs/reference/)), NWD sample list and test results ([`docs/nwd-samples/`](docs/nwd-samples/)), README pictures
- [`scripts/`](scripts/): `get-nwd-samples.ps1` downloads the public NWD samples and checks their fingerprints; `ifc_check.py` (Python 3) checks IFC files independently of the program
- [`tests/`](tests/): command-line tests that start the program

## Wave 4 Autonomous BIM Design & Verification

- **Autonomous BIM Studio** starts with a rule draft. When a failing design has a repairable issue, the selected Claude or Codex CLI can propose changes. The app checks individual scores, fixed elements, draft quantities and connections before applying them.
- **8 BIM Quality Gates, 14 Items**: Architecture and brief conditions, MEP connectivity, 3D clashes and same-system overlaps, duct velocity and room supply air, pipe hydraulics, tray/BWO/KEC (including the building incomer), IFC4 element-by-element round trip and budget, and fire protection (NFPC 103 preliminary calculation, head coverage) are each rated as a 0-1 ratio and multiplied by a weight (total 100) to give the **quality score**. The score is always shown with the **model-basis share** (the weight of items read from model values, without assumptions) and the **verdict** (pass, conditional, incomplete, not evaluated, fail), and the grade is written with the verdict, for example `A (조건부)`. An item that could not be evaluated scores 0 and stays in the denominator; items of systems left out by the brief leave the denominator. If any item is calculated on assumed values (room supply air, pipe hydraulics, tray, KEC, budget, NFPC, head coverage: weight 43), the verdict is conditional, so a normal run ends as `조건부` (conditional, exit code 3).
- **High-level PlanScript Macros**: `ZONE_FLOOR`, `AUTO_TERMINALS`, `AUTO_MEP_SYSTEM`, `AUTO_SLEEVES`
- --mcp-sandbox FILE exposes 24 read tools, or 32 including edits with --allow-write. Neither mode accepts file path arguments in tools. Invalid input files or options exit with code 1. Normal exit is 0.

## Wave 5 Autonomous BIM & Delivery Bundle

- **Vector PDF Construction Drawings & Schematics (`src/pdfplot.rs`)**: A pure-Rust PDF 1.4 vector engine writes one set of drawings: plans, riser diagrams, schedules and legends, longitudinal and transverse sections, mechanical room details, spool fabrication sheets and single-line diagrams.
  - **Sheet list**: The ribbon, MCP `export_pdf_plot`, PlanScript `PDFPLOT`, the delivery package and the studio use the same list. The sheet total in the title block is the length of this list.
  - **Plan order**: By storey height (basements first).
  - **Long tables**: Schedules and the tag tables of risers and details continue on the next sheet, marked like `(1/2)`.
  - **Wide tag tables**: When the equipment columns are wider than the paper, they are split into column groups, and the storey column is repeated in each group. Text is not made smaller than 6.5 pt. A tag longer than the paper width is cut short in the middle with `...` (`start...-1-1`), and the result text gives how many.
  - **Spool sheets**: 4 by default. When not all are drawn (also when set to 0), the result text says so (`스풀 n개 중 m개`, m of n spools).
  - **Overlapping labels**: Not drawn; each sheet counts them (`표기 n개 생략(겹쳐서 그리지 않음)`; `n LABELS OMITTED (NO CLEAR PLACE)` in ASCII mode).
  - **BWO numbers**: Never left out. A number goes without a leader only to a spot where its own mark is the nearest; failing that, nearby with a thin leader, then farther away with a leader. Leaders first take spots where they do not cross another number, circle or leader. If there is still no room, the schedule lists it with its number, storey and coordinates (mm).
- **Spool / Fire / Seismic Takeoff & C3R (`src/fabspool.rs`, `src/kestimate.rs`)**: Standard-length cut splitting, fittings, `spool-schedule.csv`, fire dampers (FD), and seismic bracing unit prices. Fire dampers are counted only where a duct crosses a `FIRE_WALL=1` wall and on duct risers between floors; other wall crossings are reported for checking. The semiconductor-plant exception of Article 14 of the Korean rules on building evacuation and fire-resistant structure is not applied automatically; it is reported for checking. Fire pipe braces are preliminary quantities per straight run under the Korean fire seismic standard, Articles 10, 11 and 13 (a branch of 1.2 m or less from a riser is assumed exempt). Ducts, trays and other pipes get braces only with `seismic_nonfire` on, at an assumed 12/24 m spacing per horizontal straight run with example unit prices (to agree with the owner; KDS 41 17 00 not checked against the source text). Branch pipe fixings are not calculated.
- **Tie-In Routing & Clash Check**: The brief's `ref_obstacles` (boxes at absolute heights), `external_obstacles` (boxes from that level's floor to the next floor) and `ref_ifc_path` (placed elements with a shape in an IFC file, read as boxes) are used for avoidance and the clash check. A DXF/DWG in `underlay_path` is only attached as an underlay. A path that cannot be read is an input error.
- **Multi-level BIM** (`--auto-bim`) repeats the floor layout and links floors with risers. Room demand and segment flows determine duct sizes. `AUTOSIZE DUCT` is a separate command. Power trays connect to zone panels (the automatic design makes no comm trays); the tray item checks fill and panel connection, and the voltage drop is judged per circuit in the KEC item. Review the verdict in `agent-trace.jsonl` and `delivery-package.zip`.

## Wave 6 Construction Drawings, Engineering & 4D/OpenBIM Enhancements

- **Pure-Rust Korean Vector PDF & Fabrication Sheets (`src/pdfplot.rs`, `src/fabspool.rs`)**
  - **Korean text**: Drawn as glyph outlines. The ASCII mode (`text_mode:ascii`) keeps only ASCII characters and adds `(KR)` to names that lost Korean characters.
  - **Scale**: Drawings are at true scale. The scale in the title block and the 50 mm scale bar match the paper.
  - **Paper and scale**: A3 at 1:100 by default. If the drawing does not fit, a smaller scale is used; if it does not fit on A3 even at 1:200, it goes on A1 whatever scale was asked for. The result text says what was changed.
  - **Without a building**: The range of the rooms, text, grids and dimensions is drawn. Items left outside the plan range are counted.
  - **Long project names**: Cut short with `...`.
  - **Sections**: A-A and B-B are cut through the middle of the building and drawn to a depth of 6 m. Oblique faces are split into thin strips across the width, so overlapping parts are drawn in the right front-to-back order.
  - **Mechanical room details**: One sheet for each room with equipment or panels. The room plus 1,000 mm around it is drawn at the largest scale that fits (from 1:10; large buildings get 1:200 or smaller). Equipment outside every room goes on one `EQUIPMENT` sheet per storey (`장비` in the Korean top band).
  - **Grouping storeys**: Only storeys with the same drawn content (equipment, pipes, ducts, trays, fixtures: kind and position, size, direction, height above the floor, airflow) are grouped, as `1F-10F 동일` (`1F-10F SAME` in ASCII mode). One different pipe diameter is enough to draw them separately. Storeys that are not next to each other are written as `1F, 3F 동일`.
  - **Storeys that differ only in tags**: Grouped, with a `층별 태그` table (`TAGS BY STOREY` in ASCII mode). There is a column for each equipment kind, in the natural order of the first storey's tags (`FCU-1-2` before `FCU-1-10`). Room names and numbers are written as on the drawing (`1(KR) 101`). Grouped sheets do not draw BWO numbers; they say the numbers are on each storey's plan.
  - **Nothing to draw**: Without equipment there is no detail sheet, and without riser pieces no riser sheet; the result text gives the reason.
  - **Riser diagram**: When a middle storey has no piece, that storey is left blank. Trays are included in the per-storey count on the right.
- 35 tools. Protocol versions 2024-11-05, 2025-06-18, 2025-11-25. Use an absolute path in a window and overwrite:true to replace an existing export. With no path, content over 50,000 response characters is omitted unless inline:true. The spool schedule (`analyze_fab_spools`) first drops the CSV and, if still too long, the per-run braces and per-zone sprinkler results, keeping only the totals and a notice. Tools that return CSV text (`csv` of `analyze_fab_spools`, `tab_csv` of `export_tab_report`, `panel_schedule_csv` of `evaluate_kec_panel`) return it without U+FEFF; a file written with path starts with U+FEFF.
- The default limit counts the serialized JSON, including the id and escapes. If the required summary cannot fit, no edit is committed. If even the refusal cannot fit, the full id and error take priority. Omit offline_mode or use true for autonomous design. A false value returns isError:true.
- **Critical Index Run Engineering (`src/mepeng.rs`, `src/airflow.rs`)**: Fan static pressure (ESP) and pump head (TDH) estimates, and a simplified duct NC noise estimate. Balancing valve (`BV`/`PICV`) recommendations and valve settings are not given yet (`밸브 설정 미확인`: valve setting not checked). Pump head uses the section flows (`Q` tag, riser trace, connected equipment, assumed fixtures, in that order), and no head is given when a section has no flow (see [Known Limitations](#known-limitations)).
- **IFC4 Port Topology & Revision VE Diff (`src/openbim.rs`, `src/revdiff.rs`)**: Exports `IFCDISTRIBUTIONPORT`, `IFCRELCONNECTSPORTS` and `Pset_PlanBOM_MEP`, and reports the VE cost delta (`delta_krw`). `Pset_PlanBOM_MEP` holds only values the model has (system, spool tag, level index, and the diffuser design airflow `DesignAirFlowRate` in m3/s). Round trips of PlanBOM files restore spool tags, diffuser airflow, system codes, riser landings and rectangular rooms by storey.
- **4D Schedule & Facility Presets (`src/kestimate.rs`, `src/autobim.rs`)**: `schedule-4d.csv` (durations, person-days, spool lead times), 5 presets (`office`, `cleanroom`, `remodel`, `datacenter` (server room), `ward`), and the standard delivery bundle. A preset sets the size, room grid, floor height, diffuser spacing and airflow, room usage, included systems, budget and target score; choosing it in the studio or writing `preset` in the brief applies all of them. No redundant equipment and no hospital-specific systems are made.

## Wave 7 Engineering, Code Compliance, OpenBIM & 3D Visualization

- **HVAC Load, Embodied Carbon & TAB Sheet (`hvacload`)**: Estimates room cooling/heating loads from a fixed `W/m2` value per usage (chosen by room name) and assumed envelope and outdoor-air ratios, and back-calculates `CMH`/`LPM` (not an ASHRAE load calculation). Rooms whose usage cannot be read from the name are calculated as offices; without Room elements, each level gets one virtual zone (the outline of the level's elements, or a fixed 100 m2 on a level without elements) calculated as an office; the report gives their number and area. Embodied carbon (`kgCO2e`) is a simplified estimate: masses from length and section for ducts, pipes and trays and fixed masses per type for equipment, panels, lights, diffusers and heads, times fixed emission factors whose source and edition are unverified; it covers MEP only and is not for submission. The Korean Mechanical Equipment Act TAB balancing record (`tab-balancing-sheet.csv`) is a form for site entry with only the design values filled in: measured values, deviation, pump head, air handler static pressure, speed and current are empty, and the verdict reads `미측정` (not measured).
- **KEC 232.3.9 Panel Schedule & Vector PDF SLD (`kecpanel`, `pdfplot`)**: Cumulative incomer/feeder/branch voltage drop, `MCCB`/`ELCB` breaker (`AT/AF`) and cable selection (`panel-schedule.csv`), and a vector PDF single-line diagram (SLD). Note tags are read first (equipment `KW`, `V`, `PH`, `PF`, `EM`; lights `W`, `EM`; panels `ROLE=MDB`); without them values are assumed per type (40 W per light, one 2,400 W outlet circuit per panel, a fixed load per equipment type, power factor, demand factor, voltage and phase). Branch lengths follow the power trays (`TRAY_TRACED`), else an |dx|+|dy| estimate (`MANHATTAN_ESTIMATED`); feeders are measured from the `ROLE=MDB` panel (`MDB_TRACED`/`MDB_MANHATTAN`), else assumed as 10 m plus the level height. Lighting circuits are split every 10 fixtures or at 80% of 20 A, phases are balanced per panel, and the feeder takes the heaviest phase. Cables are chosen from the XLPE installation method E ampacity table with ambient temperature (40 °C assumed by default) and tray grouping factors (IEC 60364-5-52 B.52.12, B.52.14, B.52.17, from a manufacturer copy, not checked against the source text). Voltage-drop limits use the whole length from the incomer to the load (low voltage 3/5%, high voltage 6/8%, plus 0.005% per metre above 100 m, at most 0.5%), and the coefficients 35.6/30.8/17.8 are 20 °C copper short forms without reactance, so they give less drop than at the real operating temperature. The building incomer breaker is selected too, and the short-circuit current is calculated only when both `transformer_kva` and `transformer_z_pct` are given (breaking capacity kA is a frame-size default, not checked against the source text). The SLD is split into sheets by column width. Fire and emergency loads come from the `EM=1`/`EM=0` tag first, else from a word in the name or mark (FIRE, FP, SPRINKLER(S), EMERGENCY LIGHT(ING), EXIT LIGHT(ING), EXIT SIGN, 소화, 소방, 제연, 배연, 스프링클러, 유도등, 비상조명, 비상등; 소화기 and 소화조 excluded) with a confirmation notice (no deduction). Their demand factor is 1.00, and a fire circuit feeding lights keeps the lighting limit. The `*Source` CSV columns and check cells (`OK_ASSUMED`/`NG_ASSUMED`) and the `*` and `[V]` (panel not in the model) marks on the SLD show this; a model with nothing electrical is `not_applicable`.
- **NFPC 103 Sprinkler Hydraulics & Hunter FU/DFU (`nfpc`, `mepeng`)**: Preliminary end-head pressure (`>= 0.1 MPa`) and flow (`>= 80 L/min`) calculation, and `Hunter FU`/`DFU` peak flow (`LPM`). The pipes are followed from the source (a pump, else the open end of the lowest riser, else the worst path from the widest open ends, marked `수원 미상`: source unknown) to each head, and the required supply pressure adds, section by section with its inner diameter and downstream head count, friction (Hazen-Williams C=120, KS D 3507 not checked against the source text), fitting equivalent lengths, height difference and the alarm valve loss (`alarm_loss_mpa`). The number of heads open at once comes from NFTC 103 table 2.1.1.1 (storeys, 8 m height, `fire_occupancy`), capped at the largest head count on a level, at a fixed 80 L/min per head. Pipe sizes are checked against NFPC 103 table 1, column 가 (closed heads, ordinary hazard assumed), and a section beyond the table says `수리계산 필요` (hydraulic calculation needed). Eight heads per side, a 40A cross main, velocity (6 m/s on branches, 10 m/s elsewhere), 1.2 MPa overpressure and a 3,000 m2 zone are checked as well. The table values (NFPC 103 table 1, NFTC 103 table 2.1.1.1) are not checked against the source text. The supply pressure (MPa) is given by the brief `fire_supply_mpa` or `NFPC source_mpa`; without it nothing is assumed and the pressure check is held (`급수압 미입력`: no supply pressure). Loops and gridded pipes are not calculated (`not_evaluable`), flow sharing between several sources is not checked, and heads the source does not reach are counted as unconnected (`미연결`). The result is one of `not_applicable`, `not_evaluable`, `preliminary` or `fail`, never pass, and `fail` appears only when the source is known and a check falls short. FU and DFU read the room note tags `WC`, `UR`, `LAV`, `SK`, `SH` (whole counts) and `FV=1` (flush valve) first, else estimate from restroom area (one WC, urinal and lavatory per 12 m2, flush valves assumed), kitchen area (one sink per 15 m2), or water/drain pipe length (one set per 10 m), in that order; no pipe size is given without a basis. The FU and DFU values are foreign reference values from NYC PC 2022 E103.3, 709.1 and 710.1; their use in Korea is not checked against the source text.
- **COBie 2.4 Export & BCF 2.1 Import (`openbim`, `ziputil`)**
  - **COBie export**: Exports the 10 COBie 2.4 sheets (Contact, Facility, Floor, Space, Zone, Type, Component, System, Connection, Attribute) as `cobie-2.4.json` and one CSV per sheet.
  - **Contact**: Entered in the OpenBIM window. While it is empty the status is `COBie 미완성` and the missing cells are listed.
  - **Values not in the model**: Manufacturer, model, life, serial number, installation date, barcode, usable height and net area are written as `n/a`.
  - **File times**: The COBie creation date and the IFC, STEP and BCF time stamps are the export time (UTC, ending in `Z`).
  - **Reading BCF**: `.bcfzip` files are read with `Open BCF...` in the OpenBIM window or MCP `import_bcf_zip`.
  - **Viewing an issue**: Picking a viewpoint in the issue list selects its elements and sets the 3D view to the BCF camera.
  - **Safety**: Text in the file is only shown. It is never run as a command, and the model is not changed.
  - **BCF 3.0**: The comments and viewpoints inside Topic are read too, with the notice that only 2.1 was checked (`2.1만 확인함`).
  - **When no issue is left**: The error gives the reasons they were left out (a limit, a password, nesting too deep). A UTF-16 file is reported as an encoding that is not read.
  - **When an app error stops the reading**: The model, the selection and the undo history stay as they were, and the error is shown.
  - **Web version**: It cannot catch that app error. The page has to be opened again.
- **3D `Section Box` & Engineering Heatmap (`view3d`)**
  - **Section box**: The six faces are moved with the numbers in the panel at the top right or the handles at the middle of each face. The buttons are [Fit], [Selection], [This level] and [Off].
  - **Cutting**: Elements that cross the box are cut, with caps in the section colour. Linked NWD models are cut too. Long members thinner than 1 pixel on screen are also cut at the faces. In models that take long to cut, the cut is made once, when the handle or number is let go.
  - **Outside the box**: Elements are hidden and cannot be selected. Clashes outside the box are only counted.
  - **Widening the box**: Showing a clash, going to a linked element and opening a BCF issue widen the box to 500 mm around the target. A BCF issue with only a position widens it to the viewpoint's target only when that point is in the model (the elements on every level and the linked models, plus 500 mm); otherwise the box stays as it is and a notice appears at the bottom of the view. If the model would not be in view from that viewpoint, or its position or direction is not a number, the view does not move and a notice says so.
  - **7 heatmap kinds**: Duct velocity, pipe velocity, duct friction, pipe friction, tray voltage drop, cost and embodied carbon. The values are taken as they are from the calculation windows (airflow, hydronics, KEC circuits, BOM).
  - **Elements without a value**: Drawn grey and counted in the legend: pipes without `Q=`, fire and drain pipes, trays without a circuit, elements without a unit price, and values that are not numbers.
  - **Limits**: The duct and pipe limits are settings for which no basis was found, so the legend marks them `setting`. Values over the limit are red. A tray shows the voltage-drop total of the circuit through it that is closest to its limit, and that limit.
  - **Cost and carbon**: They have no limit, so the colours go from blue to amber only, never red. With 20 or more elements that have a value, the top of the scale is the value at 95 %, written as `n or more`. If that value is 0 (a map that is mostly 0), the largest value is the top. Carbon is the same simple estimate as the HVAC load item above. Cost colours leave out fittings and risers (the BOM total includes them), and the legend says so.
  - **Other elements**: Elements the chosen kind does not look at are drawn pale, and the legend says so. Linked models are not evaluated and are drawn mixed with grey.
- **MCP and delivery** (`mcp`, `autobim`)
  - **MCP tools**: The built-in server offers 35 tools. Unknown arguments are errors. For a wrong argument, the error names the tool and says why (unknown argument, empty value, accepted type, range, values, default, and for an array the type of its items).
  - **`export_pdf_plot`**: Takes `include_sld` (single-line diagrams, on by default) and `max_spool_sheets` (0 to 100, default 4). To get a file, use `path`, `overwrite` and `inline`.
  - **Delivery files**: When `--auto-bim` builds a model, the output folder contains 26 deliverables (including 10 COBie sheet CSVs in the `cobie/` folder) plus one ZIP of those files, 27 files in total.
  - **`views/plan.png`**: Shows one storey: the lowest with a floor height of 0 or more (usually 1F), or the lowest storey if there is none. The storey is written at the top left, like `PLAN 1F FL+0`. Earlier versions drew all storeys on top of each other.

## Automated Design Brief

`--auto-bim`, the studio and MCP `run_autonomous_bim` read a brief by the same rules. A brief is a JSON object or a sentence (for example `클린룸 28m x 18m 5x2실 디퓨저 800 CFM`) in UTF-8 (a BOM is fine; UTF-16 is an input error). Unknown keys, wrong types and out-of-range values are all reported at once; the output folder is then not created and the exit code is 1. MCP reports the same problems as error -32602 and leaves the model unchanged.

| Key | Values and range | Default (office) |
| :--- | :--- | :--- |
| `preset` | `office`, `cleanroom`, `remodel`, `datacenter`, `ward` | none (defaults below) |
| `base` | `new` (build on a blank model and replace the whole current model), `current` (add to the current model). Required by MCP on a model with elements | not given |
| `project_name` | a name that is not empty | `Office-L1-MEP` |
| `level`, `levels` | first level 0-49 (0 is L1), number of levels 1-50 | 0, 1 |
| `width_mm`, `depth_mm` | 4,000-200,000 | 24,000, 16,000 |
| `floor_height_mm` | 3,000-12,000 | 3,900 |
| `rooms_x`, `rooms_y` | 1-10, 1-8 | 3, 2 |
| `corridor_mm` | 0 or 1,200-6,000; total corridor width at most 45% of the depth; not given when `rooms_y` is 1 | 2,400 |
| `terminal_spacing_mm` | 1,200-10,000 | 4,000 |
| `cmh_per_terminal` | airflow of one diffuser, 50-5,000 CMH | 550 |
| `cfm_per_terminal` | airflow in CFM (converted to CMH, 800 CFM = 1,359.2 CMH); an error together with `cmh_per_terminal` | - |
| `room_usage` | `office`, `cleanroom`, `datacenter`, `ward` | `office` |
| `include_duct`, `include_pipe`, `include_tray`, `include_sleeves` | `true`, `false` | all `true` |
| `budget_krw` | above 0 and at most 1e13; `null` for no budget comparison | 250,000,000 (after model changes such as size, floors, rooms or included systems, only an explicit budget is compared) |
| `target_score` | 1-100; a quality score below it fails | 90 |
| `fire_supply_mpa` | fire water supply pressure 0.1-2.0 MPa | none (nothing assumed, pressure check held) |
| `fire_occupancy` | `other`, `factory`, `special_factory`, `retail`, `neighbourhood`, `transport`, `mixed`, `mixed_retail`, `underground` (used for the heads open at once) | `factory` for cleanroom, else `other` (assumed) |
| `fire_resistant` | `true`: head horizontal reach 2,300 mm, otherwise 2,100 mm | `false` |
| `fire_finish_noncombustible` | `true` when wall and ceiling finishes are all noncombustible (fire compartment area limit from the 11th storey) | none |
| `alarm_loss_mpa` | alarm valve loss at design flow, 0-10 MPa | none (`유수검지장치 손실 미확인`: alarm valve loss not checked) |
| `fire_insulation` | `true` adds fire pipe insulation to the estimate (when freeze protection or the like is needed) | `false` (left out) |
| `seismic_nonfire` | `true` adds seismic supports for ducts, trays and other pipes at example unit prices (to agree with the owner) | `false` |
| `supply_mode` | `lv` (low-voltage supply), `hv` (high-voltage supply, transformer secondary). Voltage-drop limits, the incomer check and the delivery files all follow it | `lv` |
| `demand_factors` | one or more of `lighting`, `outlets`, `power` (demand factor 0-1), `ambient_c` (10-60 °C; above 60 is a KEC input error) and `outlet_w` (0-1,000,000 W). Example: `{"lighting":0.8, "outlet_w":3000}` | 0.70, 0.50, 0.80, 40 °C, 2,400 W (assumed) |
| `incomer_length_m` | building incomer cable length 0.001-100,000 m | none (no incomer drop, cells left blank) |
| `transformer_kva`, `transformer_z_pct` | transformer 0.001-1,000,000 kVA, %Z 0.001-100. Both are needed for the short-circuit current | none (`SC_NOT_CALCULATED`) |
| `underlay_path`, `ref_ifc_path` | path of a DXF/DWG underlay or an IFC reference (relative to the brief file) | none |
| `raster_png_path` | not supported (input error) | none |
| `external_obstacles` | `[{"level":0,"cx":..,"cy":..,"hw":..,"hd":..}]` (mm, on a level being made) | none |
| `ref_obstacles` | `[[[x0,y0,z0],[x1,y1,z1]]]` boxes in absolute coordinates (mm) | none |
| `tie_ins` | `[{"name":..,"kind":"Duct"/"Pipe"/"Tray","level":..,"x_mm":..,"y_mm":..,"elev_mm":..,"size_mm":..}]` | none |

In addition the floor area (width x depth x levels) must be at most 40,000 m2 and the planned diffusers about 2,000 or fewer, and a floor beyond the AHU zone limit (18,000 CMH and 3,000 m2 per zone, at most `rooms_x` zones) is an input error that gives the limit, the current values and what to change.

A sentence brief is read as follows.

- Of the words that take a system out, only `제외`, `빼고`, `미포함` and `없이` are read (for example `덕트 제외`).
- Words such as `불필요`, `필요 없음`, `없음`, `빼 주세요`, `생략`, `사용 안 함`, `빼지 마세요` and `제외 안 함` are not read; the sentence stops as an input error. For a system the message gives both fixes: `덕트를 빼려면 "덕트 제외"로 적고, 넣으려면 이 말을 지워 주세요.` (write `덕트 제외` to take the ducts out, or delete the words to keep them).
- Storeys are written `지상 3층`. `3개층` and `세 층` stop and the message says to write `지상 3층`. `일층` to `구층` may name a floor rather than the storey count, so the message says to write `지상 2층` and so on for storeys, or to delete the word if it names a floor.
- When such words are inside a name written without quotes, the message says how to quote the name, or how to quote the name and write the fix after it (`이름 "북관", 트레이 제외`). Text in quotes after `이름`, as in `이름 "북관"`, is read only as the name.
- Words about a system the use leaves out by default (trays in a remodel) stop whether they ask to put it in or take it out, and the message says to delete them. To put it in, write `"include_tray": true` in a JSON brief. `트레이 제외` is read as written.

| Exit code | Meaning |
| :---: | :--- |
| 0 | Pass: every item evaluated from model values, at or above the target score, no critical problem |
| 1 | Input error (no output folder is created) or a file could not be written |
| 2 | Fail: a critical problem or defect (budget overrun, `CEILING_LOW`, ...) or a quality score below the target. When no model could be built, only the report (first line `생성 실패`, score `-`) and `agent-trace.jsonl` are written |
| 3 | Conditional, incomplete or not evaluated: some item is calculated on assumed values or could not be evaluated. The result of a normal run |

Reusing an output folder overwrites files with the same names as new deliverables. Files absent from this run remain in place and are identified in the report. Use a new folder to keep a previous run intact.

`include_pipe=false` omits heads and all fire, hydronic and condensate pipes, keeping ducts and air handlers. `include_duct=false` omits air handlers, diffusers, ducts, hydronic and condensate pipes. `include_tray=false` keeps lights and panels. A tie-in for an excluded system is an input error. Floors with `include_sleeves=false` omit automatic markers and charges for wall sleeves and firestopping. On the current model, edited markers and older markers of uncertain origin are preserved.

`AUTO_SLEEVES` groups crossings of the same wall, floor and system when the plan distance and the vertical gap between sections are each at most 50 mm. It uses the maximum width and height or diameter. Run it after moving a service to replace automatic markers more than 50 mm from the crossing. After a split, `CROSSING` binds automatic markers to the pieces crossing the wall. The estimate counts one sleeve and one fire seal per wall opening. Insulation, cladding and pipe painting include vertical links within a floor. Riser installation uses the smaller section at the two landings. Riser finishes are unpriced.

## Known Limitations

- **Optional AI on desktop**. Passing `--live-cli=claude` or `--live-cli=codex` to `--auto-bim` authorizes sending for that run. A bare `--live-cli` exits with code 1 before writing files. Antigravity (agy) can offer opinions only until tool restrictions are verified. Live option combinations and responses remain unverified. The web app cannot run CLI tools.
- **Automated design**: No return ducts are made; return air is assumed through the ceiling void. The outer ends of risers (connections outside the model) are not checked. The vertical links from runs to diffusers, heads and equipment are not model elements (the estimate prices them like the run they leave) and count as vertical runs in the clash check. One AHU zone carries at most 18,000 CMH and 3,000 m2 and there are at most `rooms_x` zones (up to 10), so a larger floor (for example 200 x 60 m with 10 x 4 rooms) is an input error (exit code 1). Some items are calculated on assumed values, so the verdict is conditional; 43% of the weight is calculated on assumptions.
- **Linked models**: `ref_ifc_path` reads only elements with a placement (`IFCLOCALPLACEMENT`) and a shape, as axis-aligned boxes (a turned or slanted shape grows to its bounding box). It reads extrusions (rectangle, circle, I, L, U, T, C, Z, ellipse and free curve profiles), face sets (BREP, triangles, polygons), mapped items, booleans and swept disks; other shapes are counted by kind in the run record as not read. Walls, doors, windows and openings are not read. Axes follow the IFC4 rules (IfcBaseAxis, IfcFirstProjAxis, IfcSecondProjAxis); parallel or zero-length axes are counted as not read, with the reason. Transforms with a scale of zero or less are counted as not read, with the reason. A shape whose MappingOrigin is not the default is placed where the target and the origin together put it, and the run record says `매핑 원점이 있는 형상 n개, 위치 확인 필요`. `underlay_path` is attached as an underlay only. PNG references (`raster_png_path`) are not supported and are an input error. The web version cannot read file paths, so any path key is an input error there.
- **Quality gates** fail the design when the built-in estimate exceeds the budget. A 10% overrun scores zero on that item. The IFC4 check reads back rooms, equipment names and systems exported by this app and compares elements. Storey names, elevations and heights, marks, notes, rotation, wall types and door swings are compared too. A note comes back as written (`PlanBOM_Note`); cable area, airflow and the like are also written as typed properties. When another program changed only those properties, reading follows the note and the import result gives the count and ids of the elements that differ. Blocked vertical links count as clashes. The head coverage check compares, in each wall-closed zone (each room when the walls do not close), the horizontal distance from the farthest point to a head with 2,100 mm (2,300 mm when `fire_resistant` is `true`). Restrooms, stairwells, lift shafts, pipe shafts, electrical, telecom and pump rooms are left out by a `USE=` tag or the room name, and rooms left out by name alone are reported for checking. Corridors and plant rooms are included.
- IFC import is mainly for reading back IFC made by this app. It does not reconstruct arbitrary external port networks. Without system codes, the kind of the connected IfcDistributionSystem (exhaust, water supply, hot water, drainage, fire) is used; when that does not decide it, ducts and diffusers are read as supply air and pipes as cold water, and `계통을 알 수 없음 n개` reports how many. Zero flow indicates missing data if a diffuser has no recognized flow property.
- **TAB record**: There is no way to enter measurements. Design values come from the diffuser airflow, the traced duct airflow or `Q` tag, and the pipe flows; a row without a flow is left blank with `유량 없음` (no flow). Pump head, air handler and FCU static pressure, speed and current are left blank as `현장 기입` (site entry).
- **Mechanical Equipment Act checklist**: Most items only look at which elements the model contains, so no item is judged met; items are `needs_review` (needs review), `form_only` (form only, not measured), `missing` or `not_applicable` (codes from MCP `export_tab_report`; PlanScript `TABCSV` prints Korean names). The fire item follows the NFPC 103 result: `not_applicable` without heads, `missing` without fire pipe.
- **NFPC 103**: Every head open at once is taken at 80 L/min, with no redistribution by pressure, and losses of shut-off valves and flexible pipes are left out. The head needing the highest supply pressure is shown. Loops and gridded pipes are not calculated. The 1.7 m reach for special combustibles and stages and shading by beams or ducts are not supported. The sprinkler coverage check in the spool schedule is a rough check, not an NFPC 103 sprinkler calculation: the verdict uses the distance to the farthest point, and the area is counted in 250 mm cells split down to 31.25 mm. The result is one of `해당 없음` (not applicable), `확인 필요` (needs review), `미충족` (not covered) or `간이 점검에서 빈 곳을 찾지 못함` (no gap found in the rough check), never "met". When no zone was checked, a level has no heads, a head lies outside every zone, or a level could not be checked, the result is not `간이 점검에서 빈 곳을 찾지 못함`.
- **Pump head (TDH)** is calculated only for hydronic, cold water and hot water pipes; fire and drainage pipes are left out. Flow comes from the `Q` tag, the riser trace, the connected equipment and assumed fixtures, in that order, and no head is given when a section has no flow. A closed system uses the real return path, or twice the supply path when there is no return pipe, with a 35 kPa equipment loss. An open system has no equipment loss and adds the static head. The head is a preliminary value of (friction loss x 1.35 + equipment loss) x 1.15 plus the static head.
- **KEC panels**
  - **Source check and coefficients**: The standard values (cable ratings and correction factors, breaker ratings, default breaking capacities) have not been checked against the original texts. The voltage-drop coefficients are short forms for copper at 20 °C without reactance, so the drops come out lower than at the real operating temperature.
  - **Outlets and tags**: The model has no outlet elements, so each panel gets one assumed outlet circuit (2,400 W and 22 m by default), and loads without tags are assumptions. A `W=` inside ordinary note text is read as a tag too: `폭 W=600` (width W=600) in a light note is calculated as 600 W.
  - **Assigning loads**: Every panel in the model is calculated. A load goes to the panel it reaches along the power trays on its level, else to a same-level panel with the same `ZONE=`, else to the nearest same-level panel by |dx|+|dy| (equal: smaller ID); comm trays are not used for this.
  - **Levels without a panel**: A level with loads and no panel gets a virtual panel (`[V]`) at the centre of its loads. The circuit lengths and voltage drops of that level are the short ones measured from the virtual panel.
  - **Trays from another level**: The voltage drop along the real tray route that rises from a panel on another level is not checked; such trays are marked `전압강하 미검토` (voltage drop not checked).
  - **Short-circuit current**: The short-circuit current is calculated at each breaker only with transformer data (the transformer as a reactance, incomer and feeder cables as 20 °C resistances, no cable reactance). The formula has no voltage factor, so the current can be up to about 10% low, and a margin below 10% is reported as `차단용량 여유 10% 미만` (breaking capacity margin below 10%). Under high-voltage supply the incomer breaker is judged at the transformer secondary value.
  - **Supply mode**: The supply mode is set by `supply_mode` alone, and scoring, MCP, PlanScript and the delivery files all use it.
  - **Incomers above 800AT**: An incomer above 800AT is written as out of the table range (`OUT_OF_RANGE`) with the confirmation item `수전 방식 확인` (check the supply method; under high voltage `변압기 2차 주차단기 선정 확인`, check the transformer secondary main breaker), without a deduction. At 800AT or below, an incomer that fails the check is a `KEC_INCOMER_NG` violation.
- **COBie**: Component.Space is the smallest room holding the element's point (the middle point for linear elements); doors and windows use the rooms on both sides. An element in no room uses a `{level name}-UNASSIGNED` space. A room with neither a name nor a number gets the space name `SPACE-{id}`, and a room without a name uses its space name as the Description too. If the user already gave another room the name `SPACE-{id}`, that name stays and this room becomes `SPACE-{id}-2` (then -3, ...). Only the user can give the name, so this is not counted as a problem but reported as incomplete (`이름 없는 실 n개`). A Component name made by taking out commas or line breaks keeps the original text at the end of its Description, after `original name:`. Values the model does not hold (manufacturer, model, life, serial number) are `n/a`. The Connection sheet holds the same pairs as the IFC port connections (IfcRelConnectsPorts); when only assets are exported, connections that touch duct and pipe segments are left out and counted.
- **IFC and BCF GlobalIds**: From this version the project GUID is part of every element, storey and port GlobalId, so a model exported again no longer has the GlobalIds of IFC files exported by earlier versions, and IFC or BCF issues made from earlier exports no longer link to its elements. Export again, then make the BCF issues again. GlobalIds read from another program's IFC are kept.
- **Doors and windows in IFC**: No opening (IfcOpeningElement) is cut in the wall. Doors and windows are written as elements in the wall only, so other programs show the wall closed behind them and may count that part in wall quantities. STEP and section drawings split the wall at doors and windows.
- **ZIP times**: File times inside the delivery ZIP and `.bcfzip` are UTC. Archive tools show them as local time, so in Korea they look nine hours early.
- **Pipe sizes in IFC**: Pipe bodies are written at the outside diameter (114.3 mm for 100A) and the nominal size goes in `NominalDiameter` of `Pset_PlanBOM_MEP`, from which this app reads it back. A pipe from another program without that value keeps the diameter of its circle. Diffusers are written as two bodies: the face (60 mm high) and the neck (0.4 of the size across, 200 mm high).
- **One element of a reference IFC**: An element with several bodies (a diffuser's face and neck) gives several obstacle boxes, but a clash is counted once per element. The n of `참조 IFC 장애물 n` in the clash message and in the defect's measured value is the element's number.
- **Formula-like CSV cells**: Names starting with `=`, `+`, `-` or `@` go into CSV as they are, so a spreadsheet may read them as formulas. If a name came from a file someone else gave you, check it before opening.
- **PDF drawings**: Text on A1 sheets is the same size as on A3, so A1 sheets are easiest to read printed at full size. There is no 1:150 scale and no A2 paper yet. Storeys with different content get separate detail sheets, so a building whose riser diameters differ from storey to storey gets many detail sheets. Faces sloping in height (for example a pitched roof) are placed front or back in a section by their average depth. Where two oblique faces meet, the front-to-back order can be off by the width of one strip. A very long storey name (from about 150 characters) can make the top band text of a Korean-mode detail sheet run off the paper.
- **Small limits of the section box**: Plates thinner than 0.05 mm get no cap (it grows with the distance of the coordinates from the origin: 0.24 mm at 1 km, 2.4 mm at 10 km). Cut pieces smaller than 1 mm² may be missing. Both are too small to see on screen. Of two faces less than 0.2 mm apart in depth, one may be hidden, depending on the drawing order. After [Fit] on one level, going to another level can show an empty view because that level is outside the box; [Fit] in the notice at the bottom of the view fits it again.
- Scripts stop without applying any edits on error. Request partial:true for partial execution over MCP.

## PlanScript · Commands and aliases

```text
UNDO
REDO
HELP command
LEVEL name name:text index:int:0:10000 at:num elev:num h|height:num:1000:100000=4000
WALL  p1|from|a:xy! p2|to|b:xy! wt:wall=int t:num:50 h:num:100=4000 as:alias
DOOR  host:host! d:num:0=1000 w:num:300=900 h:num:500=2100 flip:bool=false
WINDOW|WIN  host:host! d:num:0=1000 w:num:300=1800 h:num:300=1500 sill:num:0=900
COLUMN|COL  p|pos:xy! w:num:100=500 d:num:100 h:num:500=4000
ROOM  a|p1:xy! b|p2:xy! name:text=Room num:text
GRID  a|p1:xy! b|p2:xy! label:text=1
DUCT  from|a|p1:pt! to|b|p2:pt! w:num:50=400 h:num:50=300 z:num sys:duct=sa
PIPE  from|a|p1:pt! to|b|p2:pt! dn|dia:num:10=50 z:num sys:pipe=hws
TRAY  from|a|p1:pt! to|b|p2:pt! w:num:50=300 h:num:20=100 z:num sys:power|comm
EQUIP  pos|p:xy! type:equip=fcu w:num:100 d:num:100 h:num:100 rot:num=0 radians:num name:text part:id
TERMINAL|AT  pos|p:pt! size:num:100=600 flow|flow_cmh:num:0=450 z:num=2700 sys:duct=sa
SPRINKLER|SP  pos|p:pt! z:num=2700
LIGHT  pos|p:pt! w:num:100=1200 d:num:50=300 z:num=2700 rot:num=0 radians:num
PANEL  pos|p:xy! w:num:100=800 d:num:100=300 h:num:200=1800 rot:num=0 radians:num name:text
DIM  a|p1:xy! b|p2:xy! off:num=800
TEXT  p|pos:xy! s|text:text! size:num:1=3
MOVE  id:id! dx:num=0 dy:num=0
RESIZE  id:id!
SET  id:id!
ARRAY  id:id! count:int:1:100=2 dx:num=1000 dy:num=0
DELETE|DEL  id:id!
AUTOROUTE DUCT|PIPE|TRAY z:num level:level
AUTOSIZE DUCT level:level
SHAFT|MULTI_STORY_SHAFT  pos|p:xy levels:int:1:100
TIE_IN pipe|duct|tray|hvac|elec kind:pipe|duct|tray|hvac|elec pos|p:pt! z|elev:num=2800 size|dn:num:1=150 clear|clearance:num:0=100 name:text
SPOOL
PDFPLOT  title:text sections:bool mech_detail:bool spool_iso:bool sld:bool spools:int:0:100 text_mode:outline|ascii|base14
HVACLOAD
CARBON
TABCSV
KECPANEL  supply:lv|hv
NFPC  source_mpa:num:-100:2
HUNTER
COBIE  title:text
EXPORT all|level level:level
ROUTE DUCT|PIPE from|a:pt! to|b:pt! z:num dn|dia:num:10 w:num:50 h:num:50 sys:text
CLEAR all|level level:level
CROSSING all|level level:level clearance:num:0=150
RISER pipe|duct|tray at:xy! kind:pipe|duct|tray=pipe to:int:0:100000 sys:pipe dn:num:1
BWO  level:level margin:num:0=50
HYDRONICS apply level:level index_run:bool
AIRFLOW  esp:bool
TRAYCHECK  level:level
ZONE_FLOOR  level:level w|width:num:1=24000 d|depth:num:1=16000 rooms_x|rx:int:1:100=3 rooms_y|ry:int:1:100=2 corridor:num:0:6000=2400
AUTO_TERMINALS  level:level spacing:num:1=3600 cmh:num:0 cfm:num:0
AUTO_MEP_SYSTEM  level:level duct:bool=true pipe:bool=true tray:bool=true
AUTO_SLEEVES  level:level margin:num:0=50
BIMCHECK
```
