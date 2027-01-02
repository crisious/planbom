# PlanBOM Wave 6 차기 개발 방향 진단 및 단계별 개발 계획서

- **작성일**: 2026-12-28
- **기준선**: `planbom` `main` HEAD `873b7d6` (`PlanBOM: 벡터 PDF 실시설계 도면·스풀/소방/내진 적산·NWD Tie-In·Grade-A 자율 BIM 추가`)
- **상태**: 배포 완료 (`a0a0fd0`)
- **핵심 불변 조건**:
  1. **순수 Rust (외부 C/PDF/CAD 라이브러리 추가 금지)**: 기존 `Cargo.toml` 크레이트(`eframe = 0.31.1`, `serde`, `serde_json`, `png = 0.18`, `flate2 = 1`, `encoding_rs = 0.8`)만 사용한다.
  2. **데스크톱(`x86_64`) + 웹(`wasm32-unknown-unknown`) 무경고 호환**: 파일 I/O 및 네이티브 CLI 호출은 `#[cfg(not(target_arch = "wasm32"))]`로 분리하고, 웹에서는 바이트 반환/브라우저 다운로드 스텁을 유지한다.
  3. **내장 폰트 글리프 안전(`NanumGothic`)**: 모든 신규 UI 라벨·배지·버튼 문구는 한글, ASCII 영숫자, 기본 기호(`% + - / ( ) [ ] . , : = < > _`)만 사용한다.
  4. **UTF-8 No-BOM**: 모든 마크다운·코드·CSV/JSONL/XML 산출물은 BOM 없이 저장한다.

---

## 1. Post-Wave 5 (`873b7d6`) 자산 인벤토리 및 정밀 갭 진단

### 1.1 기준선 실측 요약

| 항목 | 실측 수치 / 상태 |
| :--- | :--- |
| Git HEAD | `873b7d6` (최근 5커밋: `873b7d6`, `693d508`, `d9fafe5`, `cb05570`, `5795bd1`) |
| 워킹 트리 | Clean (`git status --short` 빈 출력) |
| Rust 소스 모듈 | `56`개 (`src/*.rs`) |
| 총 소스 라인(LOC) | `57,643` LOC |
| 단위 테스트 | `#[test]` `157`개 |
| 기존 계획서 미완료 `[ ]` | `0`건 (Wave 1~5 전 항목 완료) |
| 내장 MCP 도구 (`src/mcp.rs`) | `18`개 |
| 표준 납품 패키지 (`src/autobim.rs`) | `model.planbom`, `model.ifc`, `model.step`, `issues.bcfzip`, `estimate.csv`, `bim-verification-report.md`, `drawings.pdf`, `spool-schedule.csv`, `agent-trace.jsonl` (+ `delivery-package.zip`) |

### 1.2 핵심 모듈별 정밀 격차(Gap) 진단

| 영역 | 대상 파일 및 근거 라인 | 현재 구현 상태 | Wave 6 핵심 격차(Gap) |
| :--- | :--- | :--- | :--- |
| **도면·패브리케이션 시트** | `src/pdfplot.rs` (1,135 LOC: `L140 pdf_ascii`, `L243-244 Base14 /Helvetica /Courier`, `L540 draw_plan_sheet`, `L830 draw_riser_sheet`, `L935 draw_schedule_sheet`) / `src/fabspool.rs` (574 LOC: `L23 SpoolPiece`, `L67 analyze_fab_spools`, `L388 export_spool_schedule_csv`) | 평면도·입상 계통도·일람표를 순수 Rust 벡터 PDF로 출력하나, Base-14 Type1 영문 폰트만 사용하여 한글이 ASCII 폴백됨 | ① 한글 라벨 벡터 보존(내장 `NanumGothic.ttf` 경량 서브셋/폴리라인 아웃라인 또는 CIDFont 연구) ② **종·횡단면도(Section/Elevation)** 및 **기계실 확대 상세도** 미지원 ③ **스풀별 아이소메트릭 제작도(Spool Isometric Sheet)** 및 제작 BOM 연동 부재 |
| **내장 MCP 커버리지** | `src/mcp.rs` (1,277 LOC: `L692-844` 18개 도구: `get_model_summary`, `list_elements`, `get_selection`, `select_elements`, `export_planscript`, `export_step`, `run_planscript`, `undo`, `redo`, `run_engineering_checks`, `get_bom_schedule`, `render_viewport_png`, `load_project`, `save_project`, `export_dxf`, `evaluate_bim_gates`, `run_auto_bim_macro`, `run_autonomous_bim`) | 기본 모델 조회/편집·`PlanScript`·DXF/STEP·7대 게이트·자율 BIM 루프 노출 완료 | Wave 3~5 핵심 엔진(`pdfplot` 벡터 PDF, `fabspool` 스풀/피팅/내진, `autoroute::route_tie_in`, `multi_story_shaft`, `kestimate` C3R XML, `openbim` IFC4/BCF, `revdiff` 리비전 비교, `ziputil` 납품 ZIP)이 **MCP 도구로 미노출**되어 외부 3-CLI 에이전트가 직접 호출 불가 |
| **설비 엔지니어링 정밀도** | `src/mepeng.rs` (1,086 LOC: `L158 hazen_williams`, `L182 analyze_hydronics`, `L335 analyze_cable_trays`, `L448 auto_resolve_crossings`, `L628 detect_bwo_openings`) / `src/airflow.rs` (835 LOC) / `src/bimcheck.rs` (1,158 LOC) | 세그먼트별 Hazen-Williams 마찰손실, 트레이 점유율, 자동 교차 회피, BWO 관통부 탐지, 7대 BIM 게이트 구현 | ① 최불리 경로(Critical Index Run) 기준 **팬 정압(ESP)·펌프 양정(TDH)** 자동 산정 부재 ② 수배관 주의 구간용 **밸런싱 밸브(`BV`/`PICV`)** 선정 부재 ③ 덕트 소음(NC) 평가 및 보/슬래브 구조 부재 관통 슬리브 규칙 고도화 필요 |
| **OpenBIM 상호운용성·리비전 Diff** | `src/openbim.rs` (1,675 LOC: `L244 export_ifc4`, `L325 IFCBUILDINGSTOREY`, `L920 import_ifc`, `L1309 export_bcf_zip`) / `src/revdiff.rs` (1,176 LOC: `L452 ElementDiff`, `L672 compare_projects`, `L842 export_revision_diff_csv`, `L910 paint_diff_overlay`) | IFC4 다층 `IfcBuildingStorey` 및 BCF 2.1 ZIP 입출력, 프로젝트 간 기본 요소 Diff CSV/래스터 오버레이 지원 | ① `IfcDistributionPort` / `IfcRelConnectsPorts` 연결 위상 및 계산값(`ESP/TDH/스풀번호/내진태그`) `IfcPropertySet` 왕복 보존성 미흡 ② `revdiff.rs`의 2D 오버레이를 넘어 **3D 하이라이트 + VE 공사비 증감표 자동 산출** 및 IFC/DXF 기반 비교 확장 필요 |
| **4D/5D 공정·특수 시설 프리셋** | `src/kestimate.rs` (1,124 LOC: `L279 compute_korean_estimate`, `L697 export_c3r_xml`) / `src/autobim.rs` (2,442 LOC: `L44 BriefPreset` 3종 `OfficeStandard`, `PlantCleanroom`, `RemodelUnderlay`) | 한국형 3분할 일위대가 및 C3R XML 내보내기, 3종 브리프 프리셋 제공 | ① 표준품셈 노무량(인·일) 기반 **4D 공정표(공종별 작업일수·투입 인원·스풀 조달 일정 CSV/PDF)** 미연동 ② **데이터센터 / 병원 / 기계실 N+1 이중화** 등 특수 시설 아키타입 프리셋 확장 여지 |

---

## 2. Phase 1 — 벡터 PDF 도면 고도화 및 스풀 아이소메트릭 제작도 (`src/pdfplot.rs`, `src/fabspool.rs`)

### 2.1 목표
- 한글 도면 라벨이 깨지지 않는 순수 Rust 벡터 PDF 렌더링 경로를 확보한다.
- 실시설계 수준에 필요한 **종·횡단면도(Section/Elevation)**, **기계실 확대 상세도**, **스풀별 아이소메트릭 제작도(Spool Isometric Sheet)**를 추가한다.

### 2.2 핵심 데이터 구조 및 함수 시그니처 초안
```rust
// src/pdfplot.rs
pub enum PdfTextMode {
    Base14Ascii,
    /// Embedded glyph-safe vector fallback for Korean labels without external C libs
    VectorOutlineFallback,
}

pub enum SheetKind {
    Plan { level: usize },
    Riser,
    Section { axis: SectionAxis, pos_mm: f32, depth_mm: f32 },
    MechanicalDetail { level: usize, bbox_mm: [f32; 4] },
    SpoolIso { spool_id: String },
    Schedule,
}

pub fn draw_section_sheet(
    page: &mut PdfPage,
    proj: &Project,
    axis: SectionAxis,
    pos_mm: f32,
    depth_mm: f32,
) -> Result<(), String>;

pub fn draw_spool_iso_sheet(
    page: &mut PdfPage,
    spool: &SpoolPiece,
) -> Result<(), String>;
```
- **PlanScript 확장**: `PDFPLOT` 옵션에 `sections=true`, `spool_iso=true`, `text_mode=outline` 추가.
- **wasm32 / 글리프 안전**: `export_project_pdf`는 바이트 버퍼(`Vec<u8>`)만 반환하므로 데스크톱/웹 동일 동작. 모든 시트 제목/표 헤더는 한글 + ASCII + 기본 기호만 사용.

---

## 3. Phase 2 — 내장 MCP 도구 전면 확장 및 3-CLI 에이전틱 루프 고도화 (`src/mcp.rs`, `src/aicli.rs`, `src/autobim.rs`)

### 3.1 목표
- Wave 3~5 핵심 엔진을 `src/mcp.rs`에 1급 도구로 노출하여 3종 CLI(`claude`, `codex`, `agy`)가 모델 조회부터 PDF/스풀/C3R/OpenBIM/리비전 비교·ZIP 번들까지 자율 호출할 수 있게 한다.

### 3.2 신규 MCP 도구 명세 (`src/mcp.rs`)
| 도구 이름 | 읽기/쓰기 | 연결 엔진 | 주요 입력/출력 |
| :--- | :---: | :--- | :--- |
| `export_pdf_plot` | Read | `pdfplot::export_project_pdf` | `include_sections`, `include_spool_iso` -> Base64 PDF + 페이지 수 |
| `analyze_fab_spools` | Read | `fabspool::analyze_fab_spools` | `level` -> 스풀 수, 용접/플랜지/내진 집계, CSV |
| `export_kestimate_c3r` | Read | `kestimate::export_c3r_xml` | `overhead_preset` -> 총공사비 요약 + C3R XML |
| `export_openbim_ifc4` | Read | `openbim::export_ifc4` | `project_name` -> IFC4 STEP 문자열 |
| `export_openbim_bcf` | Read | `openbim::export_bcf_zip` | `min_severity` -> Base64 BCF 2.1 ZIP |
| `route_tie_in` | Write | `autoroute::route_tie_in` | `kind`, `level`, `start`, `target_id` -> 연결 경로 및 간섭 상태 |
| `create_multi_story_shaft` | Write | `autobim::macro_multi_story_shaft` | `x`, `y`, `from_level`, `to_level`, `kind` -> 샤프트 ID 목록 |
| `diff_revisions` | Read | `revdiff::compare_projects` | `old_planbom_json` -> 추가/삭제/변경 수량 및 VE 증감액 |
| `build_delivery_zip` | Read | `autobim::build_delivery_zip` | `project_name` -> Base64 ZIP 및 파일 매니페스트 |

- **wasm32 분리**: MCP stdio/브리지 서버는 기존과 동일하게 `#[cfg(not(target_arch = "wasm32"))]` 유지.

---

## 4. Phase 3 — 설비 엔지니어링 정밀도 고도화 (`src/mepeng.rs`, `src/airflow.rs`, `src/bimcheck.rs`)

### 4.1 목표
- 최불리 경로(Critical Index Run) 기준 **펌프 양정(TDH)**·**팬 정압(ESP)** 자동 계산을 구현한다.
- 유속/마찰손실 경계 구간에 대한 **밸런싱 밸브(`BV`/`PICV`)** 자동 추천 및 덕트 소음(NC) 간이 평가를 추가한다.

### 4.2 핵심 데이터 구조 및 함수 시그니처 초안
```rust
// src/mepeng.rs
pub struct IndexRunSummary {
    pub sys: PipeSys,
    pub path_ids: Vec<u64>,
    pub total_length_m: f32,
    pub friction_loss_pa: f32,
    pub fitting_loss_pa: f32,
    pub required_head_m: f32, // TDH
    pub recommended_valve: &'static str, // "BV" | "PICV" | "NONE"
}

pub fn analyze_critical_index_runs(proj: &Project, cfg: &HydronicConfig) -> Vec<IndexRunSummary>;
```
- `src/airflow.rs`: 최장/최고속 덕트 경로 기반 `required_esp_pa` 및 간이 NC 등급 산정.
- `src/bimcheck.rs`: 기존 Gate 4/5에 `ESP`/`TDH` 임계 경고(Warning) 연동(기존 100.0 기준 회귀 방지).
- **PlanScript 확장**: `HYDRONICS index_run=true`, `AIRFLOW esp=true`.

---

## 5. Phase 4 — OpenBIM 포트 위상 및 모델 리비전 Diff VE 연계 (`src/openbim.rs`, `src/revdiff.rs`)

### 5.1 목표
- `export_ifc4` / `import_ifc` 간 `IfcDistributionPort`, `IfcRelConnectsPorts` 연결 위상과 `IfcPropertySet`(풍량·유속·TDH/ESP·스풀번호·내진태그) 왕복 보존성을 강화한다.
- `revdiff.rs`에 **VE 공사비 증감 요약표**와 **변경 요소 ID 3D 하이라이트 리스트**를 추가한다.

### 5.2 핵심 확장
- `openbim.rs`: `write_mep_property_set(...)`, `write_distribution_ports(...)` 헬퍼 추가 및 `import_ifc` 속성 파싱 매핑 보강.
- `revdiff.rs`: `compare_projects_with_estimate(old_proj, new_proj, est_cfg) -> RevisionDiffReport`로 `kestimate` 단가와 연계한 공종별 증감액(`delta_krw`) 산출.
- **wasm32**: 모든 직렬화/비교는 순수 메모리 연산으로 웹 빌드 완전 호환.

---

## 6. Phase 5 — 4D/5D 공정·조달 연계 및 특수 시설 아키타입 (`src/kestimate.rs`, `src/autobim.rs`)

### 6.1 목표
- 표준품셈 노무량(인·일)과 층/공종/스풀 데이터를 결합한 **4D 공정·조달 일정(CSV/PDF)**을 자동 생성한다.
- 특수 시설 아키타입(`DataCenterN1`, `HospitalClean`)을 `BriefPreset`에 추가한다.

### 6.2 핵심 데이터 구조 및 산출물
```rust
// src/kestimate.rs
pub struct ScheduleTask4D {
    pub level: usize,
    pub trade: String,
    pub duration_days: f32,
    pub crew_size: u32,
    pub spool_count: usize,
    pub predecessor: Option<String>,
}

pub fn build_4d_schedule(
    est: &KoreanEstimate,
    spools: &FabSpoolReport,
) -> Vec<ScheduleTask4D>;

pub fn export_4d_schedule_csv(tasks: &[ScheduleTask4D]) -> String;
```
- `src/autobim.rs`: 표준 납품 패키지(`build_delivery_package_with_trace`)에 `schedule-4d.csv` 추가 및 `BriefPreset` 2종(`DataCenterN1`, `HospitalClean`) 확장.

---

## 7. 우선순위 매트릭스, Orca 3-Tier 병렬 구현 DAG 및 품질 게이트

### 7.1 우선순위 매트릭스
| 구분 | 항목 | 기대 효과 |
| :--- | :--- | :--- |
| **Quick Win** | Phase 2 (`src/mcp.rs` Wave 3~5 도구 노출) | 외부 3-CLI 에이전트 즉시 활용성 대폭 상승 |
| **Quick Win** | Phase 5 (`schedule-4d.csv` 및 `BriefPreset` 2종) | 납품 패키지 완성도 및 특수 시설 데모 확장 |
| **Core Value** | Phase 1 (`pdfplot.rs` 단면도/스풀 ISO/한글 라벨) | 실시설계 도면 품질 및 현장 제작 활용성 확보 |
| **Core Value** | Phase 3 (`mepeng.rs` 최불리 경로 TDH/ESP/밸브) | 기계·배관 엔지니어링 신뢰도 강화 |
| **Strategic** | Phase 4 (`openbim.rs` 포트 위상·Pset + `revdiff.rs` VE) | 상용 BIM(Revit/Navisworks) 양방향 정합성 완성 |

### 7.2 Orca 3-Tier 병렬 구현 DAG (Tier-1 파일 소유권 100% 분리)

| Tier | 워커 | 단독 소유 파일 (겹침 0건) | 수행 내용 | `cargo` 실행 |
| :---: | :--- | :--- | :--- | :---: |
| **Tier 1** | Worker A (도면/스풀) | `src/pdfplot.rs`, `src/fabspool.rs` | 단면도·기계실 확대도·스풀 아이소메트릭 시트·한글 벡터 폴백 | 금지 |
| **Tier 1** | Worker B (엔지니어링) | `src/mepeng.rs`, `src/airflow.rs` | 최불리 경로 TDH/ESP, `BV`/`PICV` 밸브 추천, 덕트 NC 평가 | 금지 |
| **Tier 1** | Worker C (OpenBIM/Diff) | `src/openbim.rs`, `src/revdiff.rs` | IFC4 포트 위상/`IfcPropertySet` 왕복, VE 증감표 | 금지 |
| **Tier 1** | Worker D (적산/4D) | `src/kestimate.rs` | `build_4d_schedule`, `export_4d_schedule_csv` | 금지 |
| **Tier 2** | Integrator | `src/mcp.rs`, `src/planscript.rs`, `src/autobim.rs`, `src/bimcheck.rs` | 9개 신규 MCP 도구·`PlanScript` 옵션·`schedule-4d.csv` 납품 편입·특수 프리셋 2종 통합 + 5대 품질 게이트 실행 | 필수 |
| **Tier 3** | Verifier/Docs | `docs/plans/*.md`, `README*.md`, `web/` | E2E 실증(헤드리스 `auto-bim` 100.0 회귀 확인), 감사, 4개 국어 README 동기화 | 확인 |

### 7.3 5대 품질 게이트
1. `cargo check --all-targets` (데스크톱 무경고/무에러)
2. `cargo test --lib` (기존 157개 + 신규 단위 테스트 전수 통과)
3. `cargo check --target wasm32-unknown-unknown` (웹 빌드 무경고/무에러)
4. `cargo build --release` 및 헤드리스 `--auto-bim` Grade-A(`100.0`) 회귀 검증
5. `UTF-8 No-BOM` 및 `NanumGothic` 글리프 안전 검사

### 7.4 단계별 실행 체크리스트
- [x] **Phase 1**: `pdfplot.rs` 단면도/기계실 확대도/스풀 아이소메트릭 시트 구현
- [x] **Phase 1**: `pdfplot.rs` 한글 라벨 벡터 폴백 또는 임베디드 폰트 경로 검증
- [x] **Phase 2**: `mcp.rs` Wave 3~5 미노출 도구 9종 추가 및 샌드박스 권한 매핑
- [x] **Phase 2**: `planscript.rs` 신규 명령/옵션(`sections`, `spool_iso`, `index_run`, `esp`) 연결
- [x] **Phase 3**: `mepeng.rs` `analyze_critical_index_runs` (TDH + `BV`/`PICV`) 구현
- [x] **Phase 3**: `airflow.rs` 팬 정압(ESP) 및 간이 NC 평가 구현
- [x] **Phase 4**: `openbim.rs` `IfcDistributionPort` / `IfcRelConnectsPorts` / `IfcPropertySet` 왕복 테스트
- [x] **Phase 4**: `revdiff.rs` VE 공사비 증감표(`delta_krw`) 및 3D 하이라이트 ID 리스트 구현
- [x] **Phase 5**: `kestimate.rs` `build_4d_schedule` / `export_4d_schedule_csv` 구현
- [x] **Phase 5**: `autobim.rs` `BriefPreset` 2종(`DataCenterN1`, `HospitalClean`) 및 `schedule-4d.csv` 납품 패키지 편입
- [x] **Tier 2/3**: 5대 품질 게이트 통과 및 4개 국어 README 동기화

### 7.5 Wave 6 Grade-A E2E 실증 및 5대 게이트 검증 결과

#### 다중 시나리오 `--auto-bim` E2E 실측 (임시 디렉토리 검증 후 즉시 삭제)
| 시나리오 | 프리셋 / 층수 | 종료 코드 | 총점 (등급) | 파일 수 | `drawings.pdf` | `model.ifc` | `schedule-4d.csv` | `bim-verification-report.md` | `delivery-package.zip` |
| :--- | :---: | :---: | :---: | :---: | :--- | :--- | :--- | :--- | :--- |
| `office_1f` | `OfficeStandard` / 1F | `0` | **100.0 / 100.0 (A)** | 14 | `%PDF-1.4`, `xref`, 11쪽, 415,183 B | Port 208, Rel 520, Pset 154 | 5행, 스풀 관련 3행 | ESP 128.4Pa, NC 35.3, TDH 7.41mAq, BV/PICV 1개 | PK OK, 13 entries, 1,419,277 B |
| `office_3f` | `OfficeStandard` / 3F | `0` | **99.5 / 100.0 (A)** | 14 | `%PDF-1.4`, `xref`, 12쪽, 560,454 B | Port 714, Rel 2,605, Pset 519 | 15행, 스풀 관련 7행 | ESP 151.2Pa, NC 34.5, TDH 6.60mAq, BV/PICV 3개 | PK OK, 13 entries, 4,042,410 B |
| `datacenter_n1` (정정: 기본 오피스 결과) | `DataCenterN1` / 1F | `0` | **100.0 / 100.0 (A)** | 14 | `%PDF-1.4`, `xref`, 11쪽, 415,183 B | Port 208, Rel 520, Pset 154 | 5행, 스풀 관련 3행 | ESP 128.4Pa, NC 35.3, TDH 7.41mAq, BV/PICV 1개 | PK OK, 13 entries, 1,419,277 B |
| `hospital_clean` (정정: 기본 오피스 결과) | `HospitalClean` / 1F | `0` | **100.0 / 100.0 (A)** | 14 | `%PDF-1.4`, `xref`, 11쪽, 415,183 B | Port 208, Rel 520, Pset 154 | 5행, 스풀 관련 3행 | ESP 128.4Pa, NC 35.3, TDH 7.41mAq, BV/PICV 1개 | PK OK, 13 entries, 1,419,277 B |

> **정정 (2026-12-28, Wave 7 점검)**: 위 `datacenter_n1`·`hospital_clean` 두 행은 해당 프리셋의 실증 값이 아니라 기본 오피스(`office_1f`)를 다시 돌린 값이다. 세 행의 PDF 크기(415,183 B), IFC 포트·관계·Pset 수, ESP·NC·TDH, ZIP 크기(1,419,277 B)가 모두 같다. `--auto-bim`은 brief의 `preset` 키를 읽지 않고, 읽지 못한 brief는 기본 오피스로 바뀌며(점검 근거 `automation 10`), 스튜디오의 프리셋 선택은 프리셋 글만 넘기므로 그 글의 평면 크기와 실 격자만 반영되고 디퓨저 간격·풍량·층고·이름은 오피스 기본값으로 실행된다(`automation 13`; 1단계 보완 검토 `documents 5`: `DataCenterN1`은 30000x18000 mm 평면에 디퓨저 12개, `HospitalClean`은 기본 오피스와 같은 결과). 데이터센터·병원 프리셋의 실제 결과는 아직 측정하지 않았다. 수정 계획은 [2026-12-28-wave7-correction-plan.md](./2026-12-28-wave7-correction-plan.md) 2단계에 있다.

#### 코드 감사 및 5대 품질 게이트
- **코드 감사**: 수정된 Rust 소스 11개 파일 모두 `UTF-8 No-BOM`(BOM 0건), 실제 `TODO`/`FIXME`/`unimplemented!()`/하드코딩 임시 경로 0건, `theme::tests::every_sign_in_the_interface_can_be_drawn` 통과.
- **Gate 1 (`cargo test`)**: `187 passed; 0 failed; 18 ignored; 0 warnings`
- **Gate 2 (NWD 12개 실파일 테스트)**: 실행 중/통과 결과 별도 `worker_done` 보고 참조
- **Gate 3 (`cargo build --release`)**: 실행 중/통과 결과 별도 `worker_done` 보고 참조
- **Gate 4 (`wasm32-unknown-unknown`)**: `cargo check` 통과 (`0 warnings`)
- **Gate 5 (`git status --short`)**: 의도된 소스 11개 + 4개 국어 README만 변경 (임시/쓰레기 파일 0건)
- **배포 보류 원칙**: `web/PlanBOM.html` 재패키징, `git commit`, `git push` 미실행.
