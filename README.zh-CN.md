# PlanBOM

[한국어](README.md) · [English](README.en.md) · **中文** · [日本語](README.ja.md)

**建筑与机电设备（MEP）平面/3D 绘图及工程量清单（BOM）算量工具**

一款可并排对照平面图与 3D 视图绘制墙体、风管、管道及电气设备，并直接依据所绘模型生成物料清单（BOM）、辅材与造价汇总的设计辅助软件。同时支持无需安装、浏览器直接打开的单文件 HTML 网页版与基于 Direct3D 12 的 Windows 原生桌面版。

[快速运行](#快速运行) · [设计与算量流程](#设计与算量流程) · [从源码构建](#从源码构建) · [项目结构与许可证](#项目结构与许可证)

![PlanBOM 运行界面。顶部为功能区菜单，下方左侧为属性与项目浏览器面板，中间为 3D 等轴测设备视图，右侧为一层 HVAC 平面图。](docs/screenshot.png)

## 快速运行

- **浏览器单文件运行（无需安装）**：下载 [`web/PlanBOM.html`](web/PlanBOM.html)（Download raw file）后双击即可在浏览器中立即打开，无需联网或启动本地服务器。
- **Windows 桌面端运行**：按下方[从源码构建](#从源码构建)步骤编译基于 `wgpu`（Direct3D 12，兼容驱动下可回退至 OpenGL）的原生可执行文件。

## 设计与算量流程

1. **导入底图并绘制建筑与机电构件。** 支持导入包含旧版 CP949 韩文编码在内的 DWG/DXF 图纸作为底图，通过功能区或快捷键（`WA` 墙体、`DT` 风管、`PI` 管道、`AT` 风口末端、`ME` 设备、`DI` 尺寸标注）布置墙、门、窗、柱及风管、管道、电缆桥架与照明灯具。
2. **并排对照平面视图与 3D 视图校核尺寸和构件。** 在项目浏览器和属性面板中切换各楼层视图比例与详图等级，还可根据尺寸直接建模 3D 零件并导出为 `STL` / `OBJ` / `glTF` 格式。
3. **自动生成工程量清单（BOM）与费用汇总并导出 CSV。** 默认情况下无需连接任何外部 AI，仅依据已绘模型即可算出包含吊架、保温层、风阀、阀门等辅材与单价的 BOM 草案，以及风管、管道和管件统计表。

### 可选 AI BOM 草案辅助

在环境设置中开启 AI 草案功能并填入 Anthropic Claude API 密钥完成连通校验后，可仅基于品目、规格与数量摘要获取补充完善的 BOM 草案。程序不会上传原始完整图纸，且仅在用户主动选择保存时才将 API 密钥保存在本地电脑上。

### AI CAD、自动布线、STEP 导出与 MCP

- **多 AI CLI 联动与任务自动化**：集成并调用本地 Claude、Codex、Antigravity CLI，实现角色分工与交叉校验自动化。
- **`PlanScript` 命令行与 AI 制图副驾驶**：在底部控制台执行脚本并实时回显手动绘图/阵列操作；通过 Text-to-MEP AI 副驾驶进行 2D/3D 虚影预览及基于选中图元上下文的辅助设计。
- **内置 MCP 服务（`--mcp`）**：通过本地回环桥接运行中的桌面 GUI（`--mcp-standalone` 可切换无头模式），提供 `get_selection`、`select_elements`、`export_planscript` 与 `export_step` 工具。
- **钣金展开 BOM、自动布线与 STEP 导出**：桌面端与网页端均支持风管板厚展开 BOM、避障正交自动布线（`ROUTE` / `AUTOROUTE` / `AUTOSIZE`）以及纯 Rust ISO 10303-21 `STEP`（`.step`）3D CAD 导出。

### Wave 3 扩展功能（预算造价、OpenBIM、机电工程与图纸对比）

- **韩式三分法单价与 C3R 预算导出（`kestimate`）**：支持材料/人工/费用三分法综合单价、高空附加、保温/涂装/套管同步算量、造价汇总表及 C3R XML/CSV 导出。
- **OpenBIM `IFC4` 读写与 `BCF 2.1` 碰撞报告（`openbim`）**：纯 Rust 实现含 `Qto_*` 工程量的 `IFC4`（`.ifc`）导出/导入往返，以及内嵌离屏 PNG 快照的 `BCF 2.1`（`.bcfzip`）问题包导出。
- **水力/桥架计算与自动绕行/立管/穿墙套管（`mepeng`）**：Hazen-Williams 水管水力计算与管径自动回写、电缆桥架 60% 填充率预警与压降校核、碰撞绕行（`AUTOCROSS`）、跨层立管（`RISER`）与穿墙开洞（`BWO`）自动识别。
- **PNG 光栅底图、符号识别与版本对比（`revdiff`）**：支持 PNG 底图解码与两点比例校准、NCC/NMS 模板符号批量布置，以及新旧版本项目 VE 增减对比。

## 从源码构建

在已安装 [Rust](https://rustup.rs) 工具链（Edition 2021）的环境中，于仓库根目录执行编译：

```powershell
cargo build --release
.\target\release\bom_like_plan.exe
```

重新打包基于 WebAssembly 的单文件网页版（`web/PlanBOM.html`）的步骤详见 [`web/README.md`](web/README.md)。

## 项目结构与许可证

- [`src/`](src/)：`eframe` / `egui` 功能区界面、2D 平面与 3D 等轴测渲染器、DWG/DXF 解析器、基于规则及 Claude 联动的 BOM 算量引擎
- [`web/`](web/)：内嵌 WebAssembly 包的离线单文件网页版（[`web/PlanBOM.html`](web/PlanBOM.html)）及网页打包脚本
- [`assets/fonts/`](assets/fonts/)：用于韩/英界面切换（`한/EN`）与图纸标注的 NanumGothic 字体 — 依据 SIL Open Font License 1.1（[`assets/fonts/OFL.txt`](assets/fonts/OFL.txt)）随项目一同分发。

## Wave 4 自主 BIM 设计与验证功能

- **BIM 自主设计工作室**：联动 Claude、Codex、Antigravity 三种 CLI 的草案生成、缺陷修复与视觉审查闭环 UI（支持离线确定性回退）
- **7 大 BIM 质量门禁**：从空间完整性、MEP 连通性、3D 碰撞、风管流速、水力计算、桥架/BWO 与 IFC4 往返一致性/预算进行 0–100 评分
- **PlanScript 高级宏**：`ZONE_FLOOR`、`AUTO_TERMINALS`、`AUTO_MEP_SYSTEM`、`AUTO_SLEEVES`
- **沙盒 MCP 与批处理 CLI**：`--mcp-sandbox <dir>` 隔离桥接与 `--auto-bim <brief.json> --out <dir>` 无头 9 项交付包生成

## Wave 5 Grade-A 自主 BIM 与交付包功能

- **矢量 PDF 施工图与系统图（`src/pdfplot.rs`）**：纯 Rust PDF 1.4 矢量引擎生成多页图纸（平面图、系统图、明细表、图例）
- **预制管段/消防/抗震算量与 C3R（`src/fabspool.rs`, `src/kestimate.rs`）**：定尺分段、管件、`spool-schedule.csv`、防火阀（FD）与抗震支架单价联动
- **NWD/IFC Tie-In 与链接碰撞验证**：既有设备避障 Tie-In 自动布线及 Gate 3 链接模型 `0` 碰撞校验
- **Grade-A 多层自主 BIM（`--auto-bim`）**：`AUTOSIZE DUCT`/桥架压降自动修正、`agent-trace.jsonl` 审计轨迹与单一 `delivery-package.zip` 打包

## Wave 6 施工图、机电工程与 4D/OpenBIM 增强

- **纯 Rust 韩文矢量 PDF 与预制详图（`src/pdfplot.rs`, `src/fabspool.rs`）**：韩文矢量轮廓回退、纵横剖面图、机房放大详图与管段等轴测制作图（`spool_iso`）输出
- **27 种内置 MCP 工具（`src/mcp.rs`）**：新增 PDF 出图、管段分析、C3R、IFC4/BCF、Tie-In 布线、多层竖井、版本对比与交付 ZIP 共 9 个工具
- **最不利回路工程计算（`src/mepeng.rs`, `src/airflow.rs`）**：风机静压（ESP）、水泵扬程（TDH）、平衡阀（`BV`/`PICV`）选型推荐与风管 NC 简易噪声评估
- **IFC4 端口拓扑与版本 VE 增减表（`src/openbim.rs`, `src/revdiff.rs`）**：`IFCDISTRIBUTIONPORT`/`IFCRELCONNECTSPORTS`/`Pset_PlanBOM_MEP` 往返保留及分项造价增减（`delta_krw`）统计
- **4D 进度与特殊设施预设（`src/kestimate.rs`, `src/autobim.rs`）**：`schedule-4d.csv`（工期、人工、管段提前订货）、`DataCenterN1`/`HospitalClean` 预设与 **13 项＋ZIP** 标准交付包

## Wave 7 工程计算、规范校核、OpenBIM 与 3D 可视化扩展

- **热负荷、隐含碳与 TAB 调试表（`hvacload`）**：基于 ASHRAE 分室冷热负荷（`W/m2`）自动反算 `CMH`/`LPM`，按 ICE DB 系数汇总隐含碳（`kgCO2e`），并导出机械设备法 TAB 平衡调试记录表（`tab-balancing-sheet.csv`）。
- **KEC 232.3.9 配电箱计算与单线图 SLD（`kecpanel`、`pdfplot`）**：自动校验干线/支路累计压降，选型 `MCCB`/`ELCB` 断路器（`AT/AF`）与电缆规格（`panel-schedule.csv`），并生成矢量 PDF 单线结线图（SLD）图纸。
- **NFPC 103 消防水力计算与 Hunter FU/DFU（`nfpc`、`mepeng`）**：校核最不利末端喷头工作压力（`>= 0.1 MPa`）与流量（`>= 80 L/min`），并计算卫生器具 `Hunter FU`/`DFU` 同时使用流量（`LPM`）。
- **COBie 2.4 导出与 BCF 2.1 导入（`openbim`、`ziputil`）**：纯 Rust 实现 COBie 2.4 8 大核心工作表（`cobie-2.4.json`）导出，以及外部 BIM 工具 `.bcfzip` 问题包逆向导入（`import_bcf_zip`）。
- **3D `Section Box` 与工程热力图（`view3d`）**：支持 XYZ 剖切盒裁剪，以及流速、压损、压降、造价与隐含碳彩色热力图叠加显示。
- **33 项 MCP 工具与 16 项+ZIP 交付包（`mcp`、`autobim`）**：内置 MCP 工具扩展至 33 项，`--auto-bim` 可一键输出 16 项交付文件及 `delivery-package.zip`（16 个条目）。
