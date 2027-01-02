# PlanBOM

[한국어](README.md) · [English](README.en.md) · **中文** · [日本語](README.ja.md)

**建筑与机电设备（MEP）平面/3D 绘图及工程量清单（BOM）算量工具**

一款可并排对照平面图与 3D 视图绘制墙体、风管、管道及电气设备，并直接依据所绘模型生成物料清单（BOM）、辅材与造价汇总的设计辅助软件。同时支持无需安装、浏览器直接打开的单文件 HTML 网页版与基于 Direct3D 12 的 Windows 原生桌面版。

[快速运行](#快速运行) · [设计与算量流程](#设计与算量流程) · [从源码构建](#从源码构建) · [在另一台电脑上继续开发](#在另一台电脑上继续开发) · [项目结构与许可证](#项目结构与许可证)

![PlanBOM 运行界面。顶部为功能区菜单，下方左侧为属性与项目浏览器面板，中间为 3D 等轴测设备视图，右侧为一层 HVAC 平面图。](docs/screenshot.png)

## 快速运行

- **浏览器单文件运行（无需安装）**：下载 [`web/PlanBOM.html`](web/PlanBOM.html)（Download raw file）后双击即可在浏览器中立即打开，无需联网或启动本地服务器。
- **Windows 桌面端运行**：按下方[从源码构建](#从源码构建)步骤编译基于 `wgpu`（Direct3D 12，兼容驱动下可回退至 OpenGL）的原生可执行文件。

## 设计与算量流程

1. **导入底图并绘制建筑与机电构件。** 支持导入包含旧版 CP949 韩文编码在内的 DWG/DXF 图纸作为底图，通过功能区或快捷键（`WA` 墙体、`DT` 风管、`PI` 管道、`AT` 风口末端、`ME` 设备、`DI` 尺寸标注）布置墙、门、窗、柱及风管、管道、电缆桥架与照明灯具。
2. **并排对照平面视图与 3D 视图校核尺寸和构件。** 在项目浏览器和属性面板中切换各楼层视图比例与详图等级，还可根据尺寸直接建模 3D 零件并导出为 `STL` / `OBJ` / `glTF` 格式。
3. **自动生成工程量清单（BOM）与费用汇总并导出 CSV。** 默认情况下无需连接任何外部 AI，仅依据已绘模型即可算出包含吊架、保温层、风阀、阀门等辅材与单价的 BOM 草案，以及风管、管道和管件统计表。

### 可选 AI BOM 草案辅助

规则草案始终在本机生成。单独的 AI 草案按钮显示所选程序或 Anthropic API。只发送已确认的品目、规格和数量，并保留实测数量。

### AI CAD、自动布线、STEP 导出与 MCP

- **AI 程序**默认关闭。首次发送前可查看程序、服务商、完整内容和大小，并选择仅本次允许、对当前项目持续允许或取消。内容可能包含图纸坐标和在绘图助手中输入的文字。
- **`PlanScript` 命令行与 AI 制图副驾驶**：在底部控制台执行脚本并实时回显手动绘图/阵列操作；通过 Text-to-MEP AI 副驾驶进行 2D/3D 虚影预览及基于选中图元上下文的辅助设计。
- **MCP** --mcp 会立即修改已打开的窗口中的模型。用 Ctrl+Z 撤销。--mcp-standalone 使用独立模型。
- **钣金展开 BOM、自动布线与 STEP 导出**：桌面端与网页端均支持风管板厚展开 BOM、避障正交自动布线（`ROUTE` 用于风管和水管，`AUTOROUTE` 用于风管、水管和桥架，`AUTOSIZE`）以及纯 Rust ISO 10303-21 `STEP`（`.step`）3D CAD 导出。

### Wave 3 扩展功能（预算造价、OpenBIM、机电工程与图纸对比）

- **韩式三分法单价与 C3R 预算导出（`kestimate`）**：支持材料/人工/费用三分法综合单价、高空附加、保温/涂装/套管同步算量、造价汇总表及 C3R XML/CSV 导出。管件按系统和高度划分的连接节点各计一次（计入该节点 ID 最小的管段），分为水管、风管、桥架和通信桥架四行（`M-FB-P`、`M-FB-D`、`M-FB-T`、`M-FB-TC`）；只有支管管径不同的异径三通不另加异径管。通信桥架单独计量（`E-T-002`、`E-T-VL-C-*`、`E-T-RS-C-*`）。单价仅为示例。
- **OpenBIM `IFC4` 读写与 `BCF 2.1` 碰撞报告（`openbim`）**：纯 Rust 实现含 `Qto_*` 工程量的 `IFC4`（`.ifc`）导出，以及 `BCF 2.1`（`.bcfzip`）问题包导出。IFC 通过 OpenBIM 窗口的 `Export IFC...`、`--auto-bim` 交付包和 MCP `export_openbim_ifc4` 导出，通过 OpenBIM 窗口的 `Open IFC...` 和 MCP `import_ifc` 读取（见 [IFC 导入](#已知限制)）。BCF 为每个位置已知的问题写入查看其构件或点的视点（碰撞窗口的碰撞查看碰撞盒），评分表缺陷还把测量值和限值写为评论。最多写入 50 个问题（超出时提示 `BCF 이슈: 전체 n개 중 50개`）。用 OpenBIM 窗口的 `Score card defects to BCF...`、`Current 3D view to BCF...` 和碰撞窗口的 `Save BCF` 保存。
- **水力/桥架计算与自动绕行/立管/穿墙套管（`mepeng`）**：Hazen-Williams 水管水力计算与管径自动回写、电缆桥架 60% 填充率预警（按截面积，`단층 포설 미확인`：未确认是否单层敷设）与配电盘连接检查，并显示经过桥架的 KEC 回路压降（通信桥架只在有 `A=` 标签时判定填充率，不做压降）、碰撞绕行（`CROSSING`）、跨层立管（`RISER`）与穿墙开洞（`BWO`）自动识别。桥架立管（`RISER … tray`）只生成电力桥架，`TIE_IN tray` 不会选通信桥架作为主干；只有通信桥架而没有可连接的管段时，会在结果中说明原因。通信桥架在 BOM 和电气明细中单独列为 `(통신)`（通信）行。
- **PNG 光栅底图、符号识别与版本对比（`revdiff`）**：支持 PNG 底图解码与两点比例校准、NCC/NMS 模板符号批量布置，以及新旧版本项目 VE 增减对比。

## 从源码构建

需要 Git、[Rust](https://rustup.rs) 工具链（Edition 2021，已在 1.100.1 上确认）和 MSVC C++ 生成工具（Visual Studio 2022 Build Tools 的“使用 C++ 的桌面开发”工作负载）。只有重新生成网页版时，还需要 `wasm32-unknown-unknown` 目标和 `wasm-bindgen-cli 0.2.130`。于仓库根目录执行编译：

```powershell
cargo build --release
.\target\release\bom_like_plan.exe
```

重新打包基于 WebAssembly 的单文件网页版（`web/PlanBOM.html`）的步骤详见 [`web/README.md`](web/README.md)。

## 在另一台电脑上继续开发

从获取到测试（预期：主体测试 1,454 通过 / 0 失败 / 26 忽略，命令行测试 10 通过，NWD 测试 33 通过）：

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

- 准备工作、预期结果与耗时、代码地图、必须遵守的规则、已确定的设计决定、剩余工作：[`docs/DEVELOPMENT.md`](docs/DEVELOPMENT.md)（韩语）
- 计划与过去的记录：[`docs/plans/README.md`](docs/plans/README.md)（韩语）
- 当前状态：`2380cc4`（2027-01-02）修复了 Wave 7 检查发现的 93 个问题。桌面版和网页版构建警告为 0。50 层自动设计仍因 10 处管道碰撞而不合格，电气与消防的基准值尚未与原文核对。

## 项目结构与许可证

- [`src/`](src/)：`eframe` / `egui` 功能区界面、2D 平面与 3D 等轴测渲染器、DWG/DXF 解析器、基于规则的 BOM 算量引擎及可选的 AI 草稿（Claude、Codex、Antigravity CLI 或 Anthropic API）
- [`web/`](web/)：内嵌 WebAssembly 包的离线单文件网页版（[`web/PlanBOM.html`](web/PlanBOM.html)）及网页打包脚本
- [`assets/fonts/`](assets/fonts/)：用于韩/英界面切换（`한/EN`）与图纸标注的 NanumGothic 字体 — 依据 SIL Open Font License 1.1（[`assets/fonts/OFL.txt`](assets/fonts/OFL.txt)）随项目一同分发。
- [`docs/`](docs/)：开发指南（[`docs/DEVELOPMENT.md`](docs/DEVELOPMENT.md)）、计划与过去的记录（[`docs/plans/`](docs/plans/)）、参考规格（[`docs/reference/`](docs/reference/)）、NWD 样例清单与测试结果（[`docs/nwd-samples/`](docs/nwd-samples/)）、README 图片
- [`scripts/`](scripts/)：下载公开 NWD 样例并核对指纹的 `get-nwd-samples.ps1`，独立于程序检查 IFC 的 `ifc_check.py`（Python 3）
- [`tests/`](tests/)：启动可执行文件进行确认的命令行测试

## Wave 4 自主 BIM 设计与验证功能

- **BIM 自主设计工作室**先按规则生成草案。如果判定未达标且仍有可修复的问题，可选择 Claude 或 Codex 提出修改。应用前会逐项检查评分、固定构件、草案数量和连接。
- **8 个 BIM 质量门禁、14 个项目**：建筑形体与任务书条件、MEP 连通性、3D 碰撞与同系统重叠、风管流速与房间送风量、管道水力、桥架/BWO/KEC（含建筑进线）、IFC4 逐图元往返比较与预算、消防（NFPC 103 初步计算、喷头覆盖）各按 0~1 的比例评估，乘以权重（合计 100）得到**质量分**。分数总是与**按模型值确认的比例**（不用假定值、从模型读取的项目所占权重）和**判定**（合格、有条件、未完成、未评估、不合格）一起显示，等级与判定一起写，如 `A (조건부)`。无法评估的项目记 0 分并留在分母中，任务书排除的系统项目从分母中去掉。只要有按假定值计算的项目（房间送风量、管道水力、桥架、KEC、预算、NFPC、喷头覆盖：权重 43），判定就是有条件，因此一般运行的判定为 `조건부`（有条件，退出码 3）。
- **PlanScript 高级宏**：`ZONE_FLOOR`、`AUTO_TERMINALS`、`AUTO_MEP_SYSTEM`、`AUTO_SLEEVES`
- --mcp-sandbox FILE 提供 24 个只读工具。加 --allow-write 后共 32 个工具，含编辑。两种模式都拒绝工具路径参数。文件不可读或选项错误时退出码为 1，正常为 0。

## Wave 5 自主 BIM 与交付包功能

- **矢量 PDF 施工图与系统图（`src/pdfplot.rs`）**：纯 Rust PDF 1.4 矢量引擎输出一整套图纸：平面图、立管图、明细表与图例、纵横剖面图、机房详图、管段预制图和单线图。
  - **图纸清单**：功能区、MCP `export_pdf_plot`、PlanScript `PDFPLOT`、交付包和工作室使用同一份清单。图签中的总张数就是这份清单的长度。
  - **平面图顺序**：按楼层高度排列（地下层在前）。
  - **长表**：明细表以及立管图和详图的标签表会接到下一张，标为 `(1/2)` 之类。
  - **宽标签表**：设备列超过图纸宽度时分成几组列，每组都重复楼层列。字号不小于 6.5 pt。比图纸宽度还长的标签在中间用 `...` 截断（`开头...-1-1`），并在结果文字中写出数量。
  - **管段预制图**：默认 4 张。没有全部画出时（设为 0 张时也一样），结果文字写 `스풀 n개 중 m개`（n 个管段中的 m 个）。
  - **重叠的标注**：不画，每张图按 `표기 n개 생략(겹쳐서 그리지 않음)`（省略 n 个标注，因重叠未画）计数。
  - **BWO 编号**：不会遗漏。只有在离自身标记最近的位置才不加引线；没有这样的位置时，用细引线放在附近，仍没有时用引线放在更远处。引线优先选择不穿过其他编号、圆圈和引线的位置。仍无位置时，在明细表中列出编号、楼层和坐标（mm）。
- **预制管段/消防/抗震算量与 C3R（`src/fabspool.rs`, `src/kestimate.rs`）**：定尺分段、管件、`spool-schedule.csv`、防火阀（FD）与抗震支架单价联动。防火阀只计穿过 `FIRE_WALL=1` 墙的风管和跨楼层的风管立管，其他穿墙处提示需要确认。韩国《建筑物避难与防火结构规则》第 14 条的半导体工厂例外不会自动适用，而是提示需要确认。消防管道抗震支撑参照韩国消防设施抗震设计标准第 10、11、13 条，按直线段估算初步数量（假定从立管引出 1.2 m 及以下的支管免设）。风管、桥架和普通管道只有启用 `seismic_nonfire` 后，才按每个水平直线段 12/24 m 间距的假定以示例单价计入（须与业主协商，KDS 41 17 00 尚未核对原文）。不计算支管固定装置。
- **Tie-In 布线与碰撞检查**：任务书中的 `ref_obstacles`（绝对高度的盒子）、`external_obstacles`（从该层楼面到上一层楼面的盒子）和 `ref_ifc_path`（把 IFC 文件中有定位和形体的图元读成盒子）用于避障和碰撞检查。`underlay_path` 的 DXF/DWG 只作为底图附加。无法读取的路径是输入错误。
- **多层自主 BIM**（`--auto-bim`）逐层重复布局，用立管连接。根据房间需求和各段风量确定风管尺寸。`AUTOSIZE DUCT` 是独立命令。电力桥架连接分区配电盘（自动设计不生成通信桥架）；桥架项目检查填充率和配电盘连接，压降在 KEC 项目中按回路判定。可在 `agent-trace.jsonl` 和 `delivery-package.zip` 查看判定依据。

## Wave 6 施工图、机电工程与 4D/OpenBIM 增强

- **纯 Rust 韩文矢量 PDF 与预制详图（`src/pdfplot.rs`, `src/fabspool.rs`）**
  - **韩文**：按字形轮廓绘制。ASCII 模式（`text_mode:ascii`）只保留 ASCII 字符，失去韩文的名称加 `(KR)`。
  - **比例**：按真实比例绘制。图签中的比例和 50 mm 比例尺与图纸一致。
  - **图纸与比例**：默认 A3 1:100。放不下时改用更小的比例；在 A3 上用 1:200 仍放不下时，不论请求的比例，都改用 A1。改动会写在结果文字中。
  - **没有建筑时**：绘制房间、文字、轴网和尺寸所在的范围。留在平面范围外的内容会计数。
  - **过长的项目名称**：末尾用 `...` 截断。
  - **剖面图**：A-A、B-B 在建筑中间剖切，绘制到 6 m 深。斜面沿宽度方向细分成条，在重叠处分清前后再绘制。
  - **机房详图**：每个有设备或配电箱的房间一张。把房间及其周围 1,000 mm 以能放下的最大比例绘制（从 1:10 起，大型建筑为 1:200 或更小）。不在任何房间内的设备每层合成一张 `EQUIPMENT`（韩文顶栏为 `장비`）。
  - **合并相同楼层**：只有绘制内容（设备、水管、风管、桥架、器具的种类与位置、尺寸、方向、离地高度、风量）相同的楼层才合并为 `1F-10F 동일`（相同）。只要有一个管径不同就分开绘制。不相邻的楼层写作 `1F, 3F 동일`。
  - **只有标签不同的楼层**：合并，并附 `층별 태그`（各层标签）表。每种设备一列，按第一层标签的自然顺序排列（`FCU-1-2` 在 `FCU-1-10` 之前）。房间名称和编号与图上一致（`1(KR) 101`）。合并的图纸不画 BWO 编号，而注明编号在各层平面图上。
  - **没有可画内容时**：没有设备就不出详图，没有立管段就不出立管图，并在结果文字中写明原因。
  - **立管图**：中间某层缺少管段时，该层留空。右侧各层数量也计入桥架。
- 35 个工具。协议版本 2024-11-05, 2025-06-18, 2025-11-25. 在窗口中 path 应为绝对路径。覆盖已有导出文件需 overwrite:true。未指定 path 且响应超过 50,000 字符时省略内容。用 inline:true 获取全文。管段明细（`analyze_fab_spools`）先省去 CSV，仍超出时再省去各管段的支撑和各分区的喷洒结果，只保留合计和提示。返回 CSV 文本的工具（`analyze_fab_spools` 的 `csv`、`export_tab_report` 的 `tab_csv`、`evaluate_kec_panel` 的 `panel_schedule_csv`）返回不带 U+FEFF 的文本，用 path 写出的文件以 U+FEFF 开头。
- 默认上限按最终 JSON 的字符数计算，包括 id 和转义字符。必要摘要放不下时不会应用更改。如果连拒绝提示也放不下，则保留完整的 id 和错误提示。自动设计时请省略 offline_mode 或设为 true。设为 false 将返回 isError:true。
- **最不利回路工程计算（`src/mepeng.rs`, `src/airflow.rs`）**：风机静压（ESP）与水泵扬程（TDH）初步估算、风管 NC 简易噪声评估。平衡阀（`BV`/`PICV`）的推荐和阀门设定尚未给出（`밸브 설정 미확인`：阀门设定未确认）。扬程按各管段流量计算（依次取 `Q` 标签、立管追踪、所连设备、卫生器具假定），有管段没有流量时不给出扬程（请参阅[已知限制](#已知限制)）。
- **IFC4 端口拓扑与版本 VE 增减表（`src/openbim.rs`, `src/revdiff.rs`）**：导出 `IFCDISTRIBUTIONPORT`/`IFCRELCONNECTSPORTS`/`Pset_PlanBOM_MEP`，并统计分项造价增减（`delta_krw`）。`Pset_PlanBOM_MEP` 只写入模型中已有的值（系统、管段标签、楼层序号、风口设计风量 `DesignAirFlowRate`，单位 m3/s）。重新导入本软件生成的 IFC 时可恢复管段标签、风口风量、系统代码、立管连接点及各层矩形房间。
- **4D 进度与设施预设（`src/kestimate.rs`, `src/autobim.rs`）**：`schedule-4d.csv`（工期、人工、管段提前订货）、5 种预设（`office` 办公、`cleanroom` 洁净室、`remodel` 改造、`datacenter` 数据中心（机房）、`ward` 病房）与标准交付包。预设规定尺寸、房间网格、层高、风口间距与风量、房间用途、包含的系统、预算和目标分；在工作室中选择或在任务书中写 `preset` 时全部生效。不生成冗余设备，也不生成医院专用系统。

## Wave 7 工程计算、规范校核、OpenBIM 与 3D 可视化扩展

- **热负荷、隐含碳与 TAB 调试表（`hvacload`）**：按房间名称选定的用途固定 `W/m2` 值以及围护结构、新风的假定比例简易估算分室冷热负荷，并反算 `CMH`/`LPM`（并非 ASHRAE 负荷计算）。无法从名称判断用途的房间按办公室计算；没有 Room 图元时，每层生成 1 个虚拟分区（取该层图元的外轮廓，没有图元的楼层固定为 100 m2）并按办公室计算，报告中注明其数量和面积。隐含碳（`kgCO2e`）是简易估算：风管、水管和桥架按长度与截面求质量，设备、配电箱、灯具、风口和喷头按类型固定质量，再乘以来源和版本均未核实的固定排放系数；只涵盖机电设备，不可用于报审。机械设备法 TAB 平衡调试记录表（`tab-balancing-sheet.csv`）是只填写设计值的现场填写表格，实测值、偏差以及水泵扬程、空调机静压、转速和电流均留空，判定栏写 `미측정`（未实测）。
- **KEC 232.3.9 配电箱计算与单线图 SLD（`kecpanel`、`pdfplot`）**：建筑进线/干线/支路累计压降、`MCCB`/`ELCB` 断路器（`AT/AF`）与电缆规格选型（`panel-schedule.csv`）以及矢量 PDF 单线结线图（SLD）。先读取备注标签（设备 `KW`、`V`、`PH`、`PF`、`EM`，灯具 `W`、`EM`，配电盘 `ROLE=MDB`），没有时按类型假定（每盏灯 40 W，每个配电盘一个 2,400 W 插座回路，各设备类型的固定容量，以及功率因数、需要系数、电压和相数）。支路长度沿电力桥架追踪（`TRAY_TRACED`），没有路径时按 |dx|+|dy| 估算（`MANHATTAN_ESTIMATED`）；干线从 `ROLE=MDB` 配电盘量取（`MDB_TRACED`/`MDB_MANHATTAN`），没有时假定为 10 m 加楼层高度。照明每 10 盏或达到 20 A 的 80% 即分回路，各配电盘分配相序，干线按最重的一相计算。电缆按 XLPE 敷设方式 E 载流量表及环境温度（默认假定 40 °C）和桥架成组校正选取（IEC 60364-5-52 B.52.12、B.52.14、B.52.17，取自厂家副本，尚未核对原文）。压降限值按从进线到负荷的全长确定（低压 3/5%，高压 6/8%，超过 100 m 的部分每米加 0.005%，最多加 0.5%）；系数 35.6/30.8/17.8 是 20 °C 铜导体、不含电抗的简式，所得压降小于实际运行温度下的值。也会选定建筑进线断路器；只有同时给出 `transformer_kva` 和 `transformer_z_pct` 时才计算短路电流（分断能力 kA 为框架默认值，尚未核对原文）。SLD 按列宽分页。消防和应急负荷优先按 `EM=1`/`EM=0` 标签判定，没有时按名称或标记中的词（FIRE、FP、SPRINKLER(S)、EMERGENCY LIGHT(ING)、EXIT LIGHT(ING)、EXIT SIGN、소화、소방、제연、배연、스프링클러、유도등、비상조명、비상등；不含 소화기 和 소화조）识别，并给出确认提示（不扣分）。消防和应急负荷的需要系数为 1.00，向灯具供电的消防回路采用照明限值。通过 CSV 的 `*Source` 列和判定栏（`OK_ASSUMED`/`NG_ASSUMED`）以及 SLD 上的 `*` 和 `[V]`（模型中不存在的虚拟配电箱）标记加以区分；没有电气图元的模型为 `not_applicable`。
- **NFPC 103 消防水力计算与 Hunter FU/DFU（`nfpc`、`mepeng`）**：末端喷头工作压力（`>= 0.1 MPa`）与流量（`>= 80 L/min`）的初步计算，以及 `Hunter FU`/`DFU` 同时使用流量（`LPM`）计算。沿管道从水源（水泵；没有时取最低层立管的开口端；两者都没有时取最粗开口端中最不利的路径，标为 `수원 미상`：水源不明）追踪到各喷头，按每段的内径和下游喷头数累加摩擦损失（Hazen-Williams C=120，KS D 3507 尚未核对原文）、管件当量长度、高差和报警阀损失（`alarm_loss_mpa`），求出所需供水压力。同时开放喷头数按 NFTC 103 表 2.1.1.1（层数、8 m 高度、`fire_occupancy`）确定，且不超过单层最多喷头数，每个喷头固定 80 L/min。管径按 NFPC 103 附表 1 的가栏（假定闭式、一般场所）检查，超出该表的管段写为 `수리계산 필요`（需要水力计算）。还检查单侧 8 个喷头、配水管 40A、流速（支管 6 m/s，其余 10 m/s）、超压 1.2 MPa 和 3,000 m2 分区。表中数值（NFPC 103 附表 1、NFTC 103 表 2.1.1.1）尚未核对原文。供水压力（MPa）通过任务书 `fire_supply_mpa` 或 `NFPC source_mpa` 给出；未给出时不作假定，暂不判定压力（`급수압 미입력`：未输入供水压力）。环状和网格状管网不计算（`not_evaluable`），多个水源之间的流量分担不作核对，水源到达不了的喷头计为未连接（`미연결`）。结果为 `not_applicable`、`not_evaluable`、`preliminary` 或 `fail` 之一，不会给出合格；只有在水源已知且有检查项不达标时才是 `fail`。FU、DFU 先读取房间备注中的 `WC`、`UR`、`LAV`、`SK`、`SH`（整数个数）和 `FV=1`（冲洗阀），没有时依次按卫生间面积（每 12 m2 一组大便器、小便器和洗手盆，假定冲洗阀）、厨房面积（每 15 m2 一个水槽）、给排水管长度（每 10 m 一组）估算；没有依据时不给出管径。FU、DFU 数值是 NYC PC 2022 E103.3、709.1、710.1 的国外参考值，在韩国的适用尚未核对原文。
- **COBie 2.4 导出与 BCF 2.1 导入（`openbim`、`ziputil`）**
  - **COBie 导出**：把 COBie 2.4 的 10 张工作表（Contact、Facility、Floor、Space、Zone、Type、Component、System、Connection、Attribute）导出为 `cobie-2.4.json` 和每张表一个 CSV。
  - **联系人**：在 OpenBIM 窗口中填写。为空时状态为 `COBie 미완성`，并列出缺少的单元格。
  - **模型中没有的值**：制造商、型号、寿命、序列号、安装日期、条形码、可用高度和净面积写为 `n/a`。
  - **文件时间**：COBie 创建日期以及 IFC、STEP、BCF 文件的时间均为导出时刻（UTC，末尾带 `Z`）。
  - **读取 BCF**：`.bcfzip` 通过 OpenBIM 窗口的 `Open BCF...` 或 MCP `import_bcf_zip` 读取。
  - **查看问题**：在问题列表中选择视点时，会选中其构件并把 3D 视图设为 BCF 相机。
  - **安全**：文件中的文字只显示，不作为命令执行，也不改变模型。
  - **BCF 3.0**：也读取 Topic 中的评论和视点，并提示只核对过 2.1（`2.1만 확인함`）。
  - **没有可读的问题时**：错误会附上排除的原因（上限、密码、嵌套过深）。UTF-16 文件会提示为不读取的编码。
  - **读取时发生应用错误时**：模型、选择和撤销记录保持不变并显示错误。
  - **网页版**：无法捕获上述应用错误，此时需要重新打开页面。
- **3D `Section Box` 与工程热力图（`view3d`）**
  - **剖切盒**：用右上面板中的数值或各面中央的手柄移动六个面。按钮有 [Fit]、[Selection]、[This level] 和 [Off]。
  - **剖切**：跨过剖切盒的图元会被剖切，并加上剖面色的封盖。链接的 NWD 模型也会被剖切。屏幕上细于 1 像素的长构件也在面上剖切。剖切耗时较长的模型在松开手柄或数值时剖切一次。
  - **盒外**：图元不显示，也不能选择。盒外的碰撞只计数。
  - **扩大剖切盒**：查看碰撞、跳到链接图元和打开 BCF 问题时，剖切盒会扩大到目标周围 500 mm。只有位置的 BCF 问题，仅当视点目标点在模型内（所有楼层的图元与链接模型的范围外扩 500 mm）时才扩大到该点；在模型外时剖切盒保持不变，并在画面下方提示。从该视点看模型不在画面内，或视点的位置或方向不是数字时，不移动视图并给出提示。
  - **热力图 7 种**：风管风速、水管流速、风管摩擦损失、水管摩擦损失、桥架压降、造价和隐含碳。数值直接取自计算窗口（风量、水系统、KEC 回路、BOM）。
  - **没有数值的图元**：以灰色绘制，并在图例中写出数量。包括没有 `Q=` 的水管、消防与排水管、没有回路的桥架、没有单价的图元和不是数字的值。
  - **限值**：风管和水管的限值是未找到依据的设定值，图例中标为 `setting`（设定值）。超过限值为红色。桥架显示经过它的回路中最接近限值的那条回路的压降合计及其限值。
  - **造价与碳**：没有限值，只用蓝到琥珀色，不用红色。有数值的图元达到 20 个以上时，色标顶端取 95 % 处的值，写作 `n or more`。该值为 0 时（大部分为 0 的图），以最大值作为顶端。碳与上面热负荷一项相同，是简易估算。造价颜色不含管件和立管（BOM 合计中包含），图例中会注明。
  - **其他图元**：所选种类不考察的图元淡显，并在图例中注明。链接模型不参与评估，混合灰色绘制。
- **MCP 和交付文件**（`mcp`、`autobim`）
  - **MCP 工具**：内置 MCP 工具共 35 项。未知参数会报错。参数有误时，错误信息写明工具名和原因（未知参数、空值、接受的类型、范围、取值、默认值，数组则为元素类型）。
  - **`export_pdf_plot`**：接受 `include_sld`（单线图，默认开启）和 `max_spool_sheets`（0~100，默认 4）。要以文件形式获取时使用 `path`、`overwrite` 和 `inline`。
  - **交付文件**：`--auto-bim` 生成模型后，在输出文件夹写出 26 个交付文件（含 `cobie/` 文件夹中的 10 个 COBie 工作表 CSV）和包含这些文件的一个 ZIP，共 27 个文件。
  - **`views/plan.png`**：只画一个楼层：楼面高度不小于 0 的最低楼层（通常是 1F）；没有这样的楼层时取最低楼层。左上角写出楼层，如 `PLAN 1F FL+0`。以前会把所有楼层叠在一起绘制。

## 自动设计任务书

`--auto-bim`、工作室和 MCP `run_autonomous_bim` 按同一规则读取任务书。任务书是 JSON 对象或一句话（例如 `클린룸 28m x 18m 5x2실 디퓨저 800 CFM`），用 UTF-8 编写（可带 BOM，UTF-16 为输入错误）。未知键、类型错误和超出范围的值会一次全部报告，此时不创建输出文件夹，退出码为 1。MCP 以错误 -32602 报告同样的问题，并且不改变模型。

| 键 | 值与范围 | 默认值（办公） |
| :--- | :--- | :--- |
| `preset` | `office`、`cleanroom`、`remodel`、`datacenter`、`ward` | 无（使用下列默认值） |
| `base` | `new`（在空模型上生成并替换整个当前模型）、`current`（在当前模型上追加）。MCP 中模型有图元时必须给出 | 未指定 |
| `project_name` | 非空名称 | `Office-L1-MEP` |
| `level`、`levels` | 起始层 0~49（0 为 L1）、层数 1~50 | 0、1 |
| `width_mm`、`depth_mm` | 4,000~200,000 | 24,000、16,000 |
| `floor_height_mm` | 3,000~12,000 | 3,900 |
| `rooms_x`、`rooms_y` | 1~10、1~8 | 3、2 |
| `corridor_mm` | 0 或 1,200~6,000；走廊宽度合计不超过进深的 45%；`rooms_y` 为 1 时不要给出 | 2,400 |
| `terminal_spacing_mm` | 1,200~10,000 | 4,000 |
| `cmh_per_terminal` | 单个风口风量 50~5,000 CMH | 550 |
| `cfm_per_terminal` | 以 CFM 给出的风量（换算为 CMH，800 CFM = 1,359.2 CMH）；与 `cmh_per_terminal` 同时给出为错误 | - |
| `room_usage` | `office`、`cleanroom`、`datacenter`、`ward` | `office` |
| `include_duct`、`include_pipe`、`include_tray`、`include_sleeves` | `true`、`false` | 均为 `true` |
| `budget_krw` | 大于 0 且不超过 1e13；`null` 表示不比较预算 | 250,000,000（更改尺寸、层数、房间数或包含的系统等模型条件后，仅比较明确指定的预算） |
| `target_score` | 1~100；质量分低于此值为不合格 | 90 |
| `fire_supply_mpa` | 消防供水压力 0.1~2.0 MPa | 无（不作假定，暂不判定压力） |
| `fire_occupancy` | `other`、`factory`、`special_factory`、`retail`、`neighbourhood`、`transport`、`mixed`、`mixed_retail`、`underground`（用于同时开放喷头数） | 洁净室为 `factory`，其余为 `other`（假定） |
| `fire_resistant` | `true` 时喷头水平距离 2,300 mm，否则 2,100 mm | `false` |
| `fire_finish_noncombustible` | 墙面和吊顶装修均为不燃材料时为 `true`（11 层及以上防火分区面积限值） | 无 |
| `alarm_loss_mpa` | 设计流量下的报警阀损失 0~10 MPa | 无（`유수검지장치 손실 미확인`：报警阀损失未确认） |
| `fire_insulation` | `true` 时把消防管道保温计入造价（需要防冻等时） | `false`（不计入） |
| `seismic_nonfire` | `true` 时以示例单价计入风管、桥架和普通管道的抗震支撑（须与业主协商） | `false` |
| `supply_mode` | `lv`（低压受电）、`hv`（高压受电，变压器二次侧）。压降限值、进线判定和交付文件都以此为准 | `lv` |
| `demand_factors` | `lighting`、`outlets`、`power`（需要系数 0~1）、`ambient_c`（10~60 °C，超过 60 为 KEC 输入错误）、`outlet_w`（0~1,000,000 W）中至少一项。例：`{"lighting":0.8, "outlet_w":3000}` | 0.70、0.50、0.80、40 °C、2,400 W（假定） |
| `incomer_length_m` | 建筑进线电缆长度 0.001~100,000 m | 无（进线压降为 0，相应栏留空） |
| `transformer_kva`, `transformer_z_pct` | 变压器 0.001~1,000,000 kVA，%Z 0.001~100。两者都有才计算短路电流 | 无（`SC_NOT_CALCULATED`） |
| `underlay_path`、`ref_ifc_path` | DXF/DWG 底图、IFC 参照形体的路径（可相对任务书文件） | 无 |
| `raster_png_path` | 不支持（输入错误） | 无 |
| `external_obstacles` | `[{"level":0,"cx":..,"cy":..,"hw":..,"hd":..}]`（mm，须在生成的楼层内） | 无 |
| `ref_obstacles` | `[[[x0,y0,z0],[x1,y1,z1]]]` 绝对坐标盒子（mm） | 无 |
| `tie_ins` | `[{"name":..,"kind":"Duct"/"Pipe"/"Tray","level":..,"x_mm":..,"y_mm":..,"elev_mm":..,"size_mm":..}]` | 无 |

此外，建筑面积（宽 x 深 x 层数）须不超过 40,000 m2，计划风口数约 2,000 个以内；超出 AHU 分区上限（每区 18,000 CMH 和 3,000 m2，区数最多为 `rooms_x`）时为输入错误，并给出上限、当前值和应修改的值。

句子任务书按以下方式读取。

- 去掉系统的说法只读取 `제외`、`빼고`、`미포함`、`없이`（例如 `덕트 제외`）。
- `불필요`、`필요 없음`、`없음`、`빼 주세요`、`생략`、`사용 안 함`、`빼지 마세요`、`제외 안 함` 这类说法不读取，并作为输入错误停止。如果是关于系统的说法，会同时给出两种改法：`덕트를 빼려면 "덕트 제외"로 적고, 넣으려면 이 말을 지워 주세요.`（要去掉风管就写 `덕트 제외`，要保留就删去这句话）。
- 层数写作 `지상 3층`。`3개층`、`세 층` 会停止，并提示写成 `지상 3층`。`일층`～`구층` 也可能指楼层位置，因此会提示：若指层数就写成 `지상 2층` 这样，若指楼层位置就删去。
- 如果未加引号的名称中有这类说法，会提示给名称加引号的写法，以及加引号后在其后写明的写法（`이름 "북관", 트레이 제외`）。像 `이름 "북관"` 这样，名称后引号中的文字只作为名称读取。
- 关于该用途默认不含的系统（如改造中的桥架）的说法，无论要求加入还是去掉，都会停止，并提示删去该说法。要加入时，在 JSON 任务书中写 `"include_tray": true`。`트레이 제외` 照原样读取。

| 退出码 | 含义 |
| :---: | :--- |
| 0 | 合格：所有项目都按模型值评估，达到目标分，无严重问题 |
| 1 | 输入错误（不创建输出文件夹）或无法写入文件 |
| 2 | 不合格：有严重问题或缺陷（预算超出、`CEILING_LOW` 等）或质量分低于目标。无法生成模型时只写报告（首行 `생성 실패`，分数 `-`）和 `agent-trace.jsonl` |
| 3 | 有条件、未完成或未评估：有按假定值计算或无法评估的项目。一般运行的结果 |

重复使用输出文件夹时，本次交付物会覆盖同名文件。本次未生成的旧文件会保留，并在报告中注明。若要保留上次结果，请指定新文件夹。

`include_pipe=false` 排除喷头和所有消防、冷热水与冷凝水管，保留风管和空调机组。`include_duct=false` 排除空调机组、散流器、风管、冷热水管及冷凝水管。`include_tray=false` 仍保留照明和配电盘。为已排除系统指定接入点会报输入错误。`include_sleeves=false` 的楼层不生成自动标记，也不计墙体套管和防火封堵费用。当前模型中已编辑的标记与来源不明的旧标记会保留。

`AUTO_SLEEVES` 将同层、同墙、同系统且平面距离和截面竖向净距均不超过 50 mm 的穿墙点合并。宽度和高度或直径分别取最大值。移动管道后再次执行时，会替换偏离超过 50 mm 的自动标记。`CROSSING` 拆分管道后，自动标记指向实际穿墙的管段。每个墙洞仅计一次套管和防火封堵。保温、外护和管道涂装包含层内竖向连接。层间立管按两端较小截面计安装费用，立管专用饰面费用未计。

## 已知限制

- **可选 AI 运行**。为 `--auto-bim` 指定 `--live-cli=claude` 或 `--live-cli=codex` 表示同意本次发送。仅指定 `--live-cli` 会在输出前返回退出码 1。Antigravity（agy）在确认工具限制生效前只提供意见。真实服务的参数组合和响应格式尚未验证。网页版不支持 CLI。
- **自动设计**：不生成回风管，假定经吊顶回风。立管的外端（模型外的连接）不作检查。从管线到风口、喷头和设备的竖向连接不是模型图元（估算按所连管线的同规格单价计入），在碰撞检查中视为竖向管段。一个 AHU 区最多 18,000 CMH 和 3,000 m2，区数最多为 `rooms_x`（最多 10），超出此范围的尺寸（例如 200 x 60 m、10 x 4 个房间）是输入错误（退出码 1）。有按假定值计算的项目，因此判定为有条件；权重的 43% 按假定值计算。
- **链接模型**：`ref_ifc_path` 只把有定位（`IFCLOCALPLACEMENT`）和形体的图元读成与坐标轴对齐的盒子（旋转或倾斜的形体会扩大为外包盒）。读取拉伸体（矩形、圆、I、L、U、T、C、Z、椭圆和任意曲线截面）、面集（BREP、三角形、多边形）、映射、布尔运算和圆管扫掠，其他形体作为未读取形体按类型在运行记录中计数。不读取墙、门、窗和开洞。轴按 IFC4 规则（IfcBaseAxis、IfcFirstProjAxis、IfcSecondProjAxis）读取，轴平行或长度为 0 时连同原因计为未读取形体。比例为 0 或以下的变换也连同原因计为未读取形体。MappingOrigin 不是默认值的形体放在目标与原点合成的位置，并在运行记录中记为 `매핑 원점이 있는 형상 n개, 위치 확인 필요`。`underlay_path` 只作为底图附加。不支持 PNG 参照（`raster_png_path`），属于输入错误。网页版无法读取文件路径，因此有路径键时为输入错误。
- **质量门禁**按内置单价估算，超出预算即判定不合格，超出 10% 时预算项为 0 分。读回本应用导出的 IFC4 房间、设备名与系统并比较构件。还比较楼层名称、标高、层高、标记（mark）、备注、旋转、墙类型和门的开向。备注按原样（`PlanBOM_Note`）读回，电缆截面积和风量等值还另写为带类型的属性。读取其他程序只改了这些属性的文件时以备注为准，并在导入结果中报告与备注不同的构件数量和编号。受阻的竖向连接计为碰撞。喷头覆盖按墙体围合的分区（墙体不闭合时按房间）逐一比较最远点到喷头的水平距离与 2,100 mm（`fire_resistant` 为 `true` 时 2,300 mm）。卫生间、楼梯间、电梯井、管道井、电气室、通信室和水泵房按 `USE=` 标签或房间名称排除，仅凭名称排除的房间会提示需要确认。走廊和机房包括在内。
- IFC 导入主要用于读回本应用生成的 IFC。无法还原外部 IFC 的任意端口网络。缺少系统代码时先看所连 IfcDistributionSystem 的类型（排风、给水、热水、排水、消防），仍无法区分时风管和散流器读为送风，管道读为冷水，并提示 `계통을 알 수 없음 n개`。散流器没有可识别的风量属性时，0 表示未输入。
- **TAB 记录表**：没有录入实测值的功能。设计值取自风口风量、追踪得到的风管风量或 `Q` 标签以及管道流量；没有流量的行留空，并写明 `유량 없음`（无流量）。水泵扬程、空调机和 FCU 静压、转速和电流栏标为 `현장 기입`（现场填写）并留空。
- **机械设备法检查表**：大多数项目只检查模型中是否有相应图元，因此任何项目都不会判定为符合，而是分为 `needs_review`（需确认）、`form_only`（仅有表格，未实测）、`missing`（未编制）、`not_applicable`（不适用）（MCP `export_tab_report` 的代码；PlanScript `TABCSV` 输出韩文名称）。消防项目跟随 NFPC 103 结果：没有喷头时为 `不适用`，没有消防管时为 `未编制`。
- **NFPC 103**：同时开放的喷头一律按 80 L/min 计，不按压力重新分配流量，并且不计开关阀和软管的损失。显示所需供水压力最高的喷头。环状和网格状管网不计算。不支持特殊可燃物和舞台部位的 1.7 m 范围，也不考虑梁和风管的遮挡。管段明细表中的喷洒覆盖检查是简易检查，而不是 NFPC 103 喷洒计算：按到最远点的距离判定，面积则把 250 mm 网格细分到 31.25 mm 来统计。结果为 `해당 없음`（不适用）、`확인 필요`（需要确认）、`미충족`（不满足）或 `간이 점검에서 빈 곳을 찾지 못함`（简易检查未发现空缺）之一，不会写为满足。没有检查任何分区、有楼层没有喷头或有喷头不在任何分区内、或有楼层未能检查时，结果不会是 `간이 점검에서 빈 곳을 찾지 못함`。
- **水泵扬程（TDH）**只计算冷热水、给水和热水管，不含消防和排水。流量依次取 `Q` 标签、立管追踪、所连设备和卫生器具假定；有管段没有流量时不给出扬程。闭式系统采用实际回水路径，没有回水管时假定为供水路径的 2 倍，并计入 35 kPa 设备损失。开式系统设备损失为 0，另加静水头。扬程为（摩擦损失 x 1.35 + 设备损失）x 1.15 再加静水头的初步值。
- **KEC 配电箱**
  - **原文核对与系数**：基准值（电缆载流量与校正系数、断路器额定值、分断能力默认值）尚未与原文核对。压降系数是 20 °C 铜、不计电抗的简式，因此算出的压降小于实际运行温度下的压降。
  - **插座与标签**：模型中没有插座图元，因此每个配电箱假定一个插座回路（默认 2,400 W、22 m），没有标签的负荷为假定值。备注普通文字中的 `W=` 也会当作标签读取：在灯具备注中写 `폭 W=600`（宽 W=600）会按 600 W 计算。
  - **负荷分配**：模型中的每个配电箱都会计算。负荷分给同层沿电力桥架能到达的配电箱；没有时分给同层 `ZONE=` 相同的配电箱；仍没有时分给同层按 |dx|+|dy| 最近的配电箱（距离相同取较小 ID）；通信桥架不用于分配。
  - **没有配电箱的楼层**：某层有负荷但没有配电箱时，在其负荷中心放置虚拟配电箱（`[V]`）。该层的回路长度和压降是从虚拟配电箱量取的较短数值。
  - **来自其他楼层的桥架**：由其他楼层配电箱经立管连来的实际桥架路径不校核压降，桥架上标注 `전압강하 미검토`（未校核压降）。
  - **短路电流**：只有在有变压器数据时才在各断路器位置计算短路电流（变压器按电抗，进线和干线电缆按 20 °C 电阻，不计电缆电抗）。公式中没有电压系数，结果最多可能比实际低约 10%，因此裕量不足 10% 时提示 `차단용량 여유 10% 미만`（分断能力裕量不足 10%）。高压受电时，进线断路器按变压器二次侧的值判定。
  - **受电方式**：受电方式只由 `supply_mode` 决定，评分、MCP、PlanScript 和交付文件都使用同一个值。
  - **超过 800AT 的进线**：进线超过 800AT 时记为超出表格范围（`OUT_OF_RANGE`），并列为确认项 `수전 방식 확인`（确认受电方式；高压时为 `변압기 2차 주차단기 선정 확인`：确认变压器二次侧主断路器的选型），不扣分。在 800AT 及以下时，进线不满足标准即为 `KEC_INCOMER_NG` 违规。
- **COBie**：Component 的 Space 是包含构件点（线状构件取中点）的最小房间，门和窗使用两侧的房间。不在任何房间中时使用 `{楼层名称}-UNASSIGNED` 房间。既无名称也无编号的房间，Space 名称为 `SPACE-{id}`；没有名称的房间把 Space 名称也写入 Description。如果用户已把另一个房间命名为 `SPACE-{id}`，该名称保持不变，这个房间改为 `SPACE-{id}-2`（若也已存在则为 -3，...）。名称只能由用户填写，因此不计为问题，而作为未完成（`이름 없는 실 n개`）提示。去掉逗号或换行后得到的 Component 名称，会把原文保留在 Description 末尾的 `original name:` 之后。制造商、型号、寿命、序列号等模型中没有的值为 `n/a`。Connection 工作表写入与 IFC 端口连接（IfcRelConnectsPorts）相同的配对。去掉风管和管道管段只导出资产时，涉及管段的连接会被省略，并报告省略的数量。
- **IFC 和 BCF 的 GlobalId**：从本版本起，构件、楼层和端口的 GlobalId 中包含项目 GUID。因此即使是同一模型，其 GlobalId 也与以前版本导出的 IFC 不同，以前导出的 IFC 或 BCF 问题不再与新导出文件的构件关联。请重新导出后再重新创建用以前文件制作的 BCF 问题。读取其他程序的 IFC 时保留其 GlobalId。
- **IFC 中的门和窗**：不在墙上开洞（IfcOpeningElement）。门和窗只作为墙上的构件写出，因此在其他程序中墙在门窗位置看起来是封闭的，墙的工程量可能包含这部分。STEP 和剖面图在门窗处把墙分开写出。
- **ZIP 文件时间**：交付 ZIP 和 `.bcfzip` 中的文件时间为 UTC。压缩工具按本地时间显示，因此在韩国看起来早 9 小时。
- **IFC 中的管道尺寸**：管道形体按外径写出（例如 100A 为 114.3 mm），公称直径写在 `Pset_PlanBOM_MEP` 的 `NominalDiameter` 中，本应用据此读回公称直径。其他程序中没有该值的管道直接使用所画圆的直径。散流器写为两个形体：本体（高 60 mm）和颈部（尺寸的 0.4 倍，高 200 mm）。
- **参照 IFC 的一个构件**：一个构件有多个形体时（散流器的本体和颈部）障碍物盒也有多个，但碰撞按构件只计一次。碰撞消息和缺陷测量值栏中 `참조 IFC 장애물 n` 的 n 是构件编号。
- **CSV 中像公式的单元格**：以 `=`、`+`、`-`、`@` 开头的名称原样写入 CSV，电子表格可能把它们当作公式。如果名称来自别人给的文件，请在打开前检查。
- **图纸 PDF**：A1 图纸上的文字与 A3 一样大，按原尺寸打印最易阅读。尚无 1:150 比例和 A2 图纸。内容不同的楼层会分别出详图，因此各层立管管径不同的建筑会有很多张详图。沿高度方向倾斜的面（如坡屋顶）在剖面图中按平均深度决定前后。斜面相接处，前后顺序可能错开一条细条的宽度。楼层名称很长时（约 150 个字符起），韩文版详图顶栏的文字可能超出图纸。
- **剖切盒的小限制**：薄于 0.05 mm 的板不加封盖（坐标离原点越远，此值越大：1 km 处为 0.24 mm，10 km 处为 2.4 mm）。小于 1 mm² 的剖切碎片可能缺失。两者在屏幕上都小到看不见。深度相差不到 0.2 mm 的两个面，可能因绘制顺序而有一面被遮住。在一个楼层上 [Fit] 后转到另一楼层，可能因该楼层在盒外而显示空白；用画面下方提示中的 [Fit] 重新适配。
- 出错时不会应用脚本。如需部分应用，请在 MCP 中指定 partial:true。

## PlanScript · 命令和别名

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
