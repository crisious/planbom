# PlanBOM Wave 7 차기 마스터 개발 계획서

- **작성일**: 2026-12-28
- **기준선**: `planbom` `main` HEAD `a0a0fd0` (Wave 6 배포 완료)
- **상태**: 배포 완료 (`13c05e2`)
- **참조 문서**:
  - [2026-12-28-wave7-reference-research.md](./2026-12-28-wave7-reference-research.md)
  - [mep-load-kec-nfpc-engineering-spec.md](../reference/wave7-specs/mep-load-kec-nfpc-engineering-spec.md)
  - [cobie24-bcf-import-tab-handover-spec.md](../reference/wave7-specs/cobie24-bcf-import-tab-handover-spec.md)
- **핵심 불변 조건**:
  1. **순수 Rust (외부 C/PDF/CAD 라이브러리 추가 금지)**: 기존 `Cargo.toml` 의존성만 사용.
  2. **데스크톱(`x86_64`) + 웹(`wasm32-unknown-unknown`) 무경고 호환**: `&[u8]` / `Vec<u8>` 버퍼 기반 설계.
  3. **내장 폰트 글리프 안전(`NanumGothic`)**: 한글, ASCII 영숫자, 기본 기호(`% + - / ( ) [ ] . , : = < > _`)만 사용.
  4. **UTF-8 No-BOM**: 모든 산출물 BOM 없이 저장.

---

## 1. Post-Wave 6 (`a0a0fd0`) 자산 인벤토리 및 실무 격차 진단

| 항목 | 실측 수치 |
| :--- | :--- |
| Git HEAD | `a0a0fd0` (워킹 트리 Clean) |
| Rust 소스 모듈 | `56`개 (`src/*.rs`) |
| 총 소스 라인(LOC) | `60,845` LOC |
| 단위 테스트 | `#[test]` `166`개 |
| 내장 MCP 도구 (`src/mcp.rs`) | `27`개 (`L25-56` 조회/변환/라우팅/자율BIM) |
| 표준 납품 패키지 (`src/autobim.rs`) | 12~13종 파일 + `delivery-package.zip` |

**핵심 실무 격차**:
- 설계 전단: `Room` 기반 냉난방 열부하(`W/m2`) -> `CMH`/`LPM` 자동 역산 부재.
- 법규·전기: `KEC 232.3.9` 분전반 부하계산서/보호협조/단선결선도(SLD) PDF 부재.
- 소방·위생: `NFPC 103` 말단 검증(`>= 0.1 MPa`, `>= 80 L/min`) 및 `Hunter FU/DFU` 부재.
- 지속가능성/인수인계: 내재 탄소(`kgCO2e`), `COBie 2.4`, 기계설비법 `TAB` 기록표, `import_bcf_zip` 부재.
- 뷰어 UX: 3D `Section Box` 및 엔지니어링 `Heatmap` 오버레이 부재.

---

## 2. Phase 1 — 실별 열부하 · 내재 탄소(LCA) · 기계설비법 TAB 엔진 (`src/hvacload.rs`, 신규)

- **목표**: `Room` 면적/용도/환기횟수 기반 냉난방 열부하(`W`, `W/m2`) -> `CMH`/`LPM` 자동 역산, ICE DB 계수 기반 `kgCO2e` 집계, 기계설비법 `TAB` 측정 기록표 CSV 생성.
- **핵심 시그니처 초안**:
```rust
pub struct RoomLoadResult {
    pub room_id: u64,
    pub sensible_w: f32,
    pub latent_w: f32,
    pub supply_cmh: f32,
    pub chilled_water_lpm: f32,
}
pub fn compute_room_loads(proj: &Project) -> Vec<RoomLoadResult>;
pub fn compute_embodied_carbon_kg(proj: &Project) -> f32;
pub fn export_tab_balancing_csv(proj: &Project) -> String;
```
- **PlanScript**: `HVACLOAD`, `CARBON`, `TABCSV`
- **MCP**: `compute_hvac_loads`, `export_tab_report`

---

## 3. Phase 2 — KEC 분전반 부하계산서 · 차단기 · 단선결선도(SLD) (`src/kecpanel.rs`, 신규 + `src/pdfplot.rs`)

- **목표**: `KEC 232.3.9` 간선/분기 누적 전압강하 판정, `I_b <= I_n <= I_z` 보호협조, `MCCB/ELCB` `AT/AF` 자동 선정 및 벡터 PDF 단선결선도(SLD) 시트 추가.
- **핵심 시그니처 초안**:
```rust
pub struct BreakerSelection {
    pub design_current_a: f32,
    pub at_a: u16,
    pub af_a: u16,
    pub cable_mm2: f32,
    pub voltage_drop_pct: f32,
    pub kec_ok: bool,
}
pub fn select_kec_breaker(power_w: f32, voltage_v: f32, pf: f32, length_m: f32, three_phase: bool, is_lighting: bool) -> BreakerSelection;
pub fn draw_sld_sheet(page: &mut PdfPage, proj: &Project) -> Result<(), String>;
```
- **PlanScript**: `KECPANEL`
- **MCP**: `evaluate_kec_panel`

---

## 4. Phase 3 — NFPC 103 소방 수리계산 & Hunter FU/DFU (`src/nfpc.rs`, 신규 + `src/mepeng.rs`)

- **목표**: 최불리 말단 스프링클러 헤드 방수압(`>= 0.1 MPa`)·방수량(`>= 80 L/min`) 검증, `Hazen-Williams (C=120)` 손실 계산, 위생기구 `Hunter FU`/`DFU` 동시사용유량(`LPM`) 산출.
- **핵심 시그니처 초안**:
```rust
pub struct SprinklerCheck {
    pub end_pressure_mpa: f32,
    pub end_flow_lpm: f32,
    pub friction_loss_mpa: f32,
    pub pass: bool,
}
pub fn verify_nfpc103_sprinkler(flow_lpm: f32, inner_d_mm: f32, length_m: f32, source_mpa: f32) -> SprinklerCheck;
pub fn hunter_fu_to_lpm(fu: f32, flush_valve_dominant: bool) -> f32;
```
- **PlanScript**: `NFPC`, `HUNTER`
- **MCP**: `verify_nfpc103`

---

## 5. Phase 4 — COBie 2.4 내보내기 & BCF 2.1 역임포트 (`src/openbim.rs`, `src/ziputil.rs`)

- **목표**: COBie 2.4 8대 필수 시트 CSV/JSON 출력 및 외부 BIM 도구 `.bcfzip` 역임포트(`import_bcf_zip`).
- **핵심 시그니처 초안**:
```rust
pub struct ImportedBcfTopic {
    pub guid: String,
    pub title: String,
    pub status: String,
    pub camera_pos_mm: Option<[f32; 3]>,
    pub selected_guids: Vec<String>,
}
pub fn export_cobie24_csvs(proj: &Project) -> Vec<(String, String)>;
pub fn import_bcf_zip(bytes: &[u8]) -> Result<Vec<ImportedBcfTopic>, String>;
```
- **MCP**: `export_cobie24`, `import_bcf_zip`
- **wasm32**: 파일 경로 없이 `&[u8]` / `Vec<u8>` 전용.

---

## 6. Phase 5 — 3D Section Box · 엔지니어링 Heatmap 오버레이 (`src/view3d.rs`, `src/panels.rs`)

- **목표**: 3D 뷰포트 Z/X/Y 클리핑 박스(Section Box) 및 유속·압력손실·전압강하·공사비·내재탄소 컬러 히트맵 모드 추가.
- **핵심 시그니처 초안**:
```rust
pub enum HeatmapMode { None, Velocity, PressureLoss, VoltageDrop, Cost, EmbodiedCarbon }
pub struct SectionBox { pub enabled: bool, pub min_mm: [f32; 3], pub max_mm: [f32; 3] }
```
- **NanumGothic 안전**: `단면 박스`, `히트맵`, `유속`, `압력손실`, `전압강하`, `공사비`, `탄소배출` 등 안전 글리프만 사용.

---

## 7. 우선순위 매트릭스 · Orca 3-Tier 병렬 DAG · 품질 게이트

### 7.1 우선순위
- **Quick Win**: Phase 1 (`hvacload.rs`: 열부하/탄소/TAB CSV), Phase 3 (`nfpc.rs`: NFPC 103 & Hunter FU/DFU).
- **Core Value**: Phase 2 (`kecpanel.rs` + `pdfplot.rs` SLD), Phase 4 (`openbim.rs` COBie 2.4 & BCF 역임포트).
- **Strategic**: Phase 5 (`view3d.rs` Section Box & Heatmap).

### 7.2 파일 소유권 100% 분리 Orca 3-Tier 병렬 구현 DAG
- **Tier 1 (병렬 작성, `cargo` 실행 금지)**:
  - Worker A: `src/hvacload.rs` (Phase 1)
  - Worker B: `src/kecpanel.rs` (Phase 2 계산 엔진)
  - Worker C: `src/nfpc.rs` (Phase 3)
  - Worker D: `src/openbim.rs`, `src/ziputil.rs` (Phase 4)
- **Tier 2 (통합 배선)**:
  - Worker E: `src/main.rs` 모듈 등록, `src/pdfplot.rs` SLD 시트, `src/mcp.rs` 신규 5개 MCP 도구(총 32종), `src/planscript.rs`, `src/view3d.rs`, `src/panels.rs`.
- **Tier 3 (검증 및 배포)**:
  - 단일 검증 워커: `cargo test`, `cargo clippy --all-targets`, `cargo check --target wasm32-unknown-unknown`, `web/PlanBOM.html` 재패키징.

### 7.3 5대 품질 게이트
1. `cargo test` 전체 통과 (신규 단위 테스트 최소 +20건, 총 186건 이상).
2. `cargo check --target wasm32-unknown-unknown` 경고 0건.
3. 모든 신규 UI 문자열 `NanumGothic` 글리프 안전.
4. `git status --short` Clean 및 모든 문서 UTF-8 No-BOM.
5. 신규 MCP 5종(총 32종) JSON 스키마 및 호출 테스트 통과.

### 7.4 실행 체크리스트
- [x] Phase 1: `src/hvacload.rs` 구현 및 단위 테스트
- [x] Phase 2: `src/kecpanel.rs` + `src/pdfplot.rs` SLD 시트 구현
- [x] Phase 3: `src/nfpc.rs` 구현 및 `mepeng.rs` 연동
- [x] Phase 4: `src/openbim.rs` COBie 2.4 & `import_bcf_zip` 구현
- [x] Phase 5: `src/view3d.rs` Section Box & Heatmap 구현
- [x] `src/mcp.rs` 신규 도구 노출 (총 33종)
- [x] 데스크톱 + `wasm32` 검증 및 5대 품질 게이트 통과
- [x] `web/PlanBOM.html` 재패키징(6,096,494 B) 및 `origin/main` 푸시 (`13c05e2`)

### 7.5 Wave 7 Grade-A E2E 실증 및 5대 게이트 검증 결과

4대 시나리오 E2E 실증(`bom_like_plan.exe --auto-bim <brief.json> --out <dir>`, 측정 직후 임시 디렉터리 삭제 확인 `Test-Path = False`):

| 시나리오 | 종료 코드 | 총점 (등급) | `delivery-package.zip` | `drawings.pdf` | `tab-balancing-sheet.csv` | `panel-schedule.csv` | `issues.bcfzip` | 리포트 지표 (`kW`/`kgCO2e`/`KEC`/`NFPC 103`) |
| :--- | :---: | :---: | :--- | :--- | :---: | :---: | :--- | :---: |
| `office_1f` (`OfficeStandard`, 1F) | `0` | **100.0 (A)** | `PK` / 16 entries / 1,698,721 B | `%PDF-1.4` / `xref` / 12p / 447,617 B | 84 data rows | 5 breaker rows | `PK` / 1 entry / 240 B | 전항목 True |
| `office_3f` (`OfficeStandard`, 3F) | `0` | **99.5 (A)** | `PK` / 16 entries / 5,173,743 B | `%PDF-1.4` / `xref` / 13p / 600,496 B | 324 data rows | 22 breaker rows | `PK` / 4 entries / 2,136 B | 전항목 True |
| `datacenter_1f` (`DataCenterN1` 실제 값, 1F) | `0` | **100.0 (A)** | `PK` / 3,171,850 B | `%PDF-1.4` / 12p / 549,738 B | 168 data rows | 파일 5줄 | 240 B | 전항목 True |
| `hospital_1f` (`HospitalClean` 실제 값, 1F) | `0` | **100.0 (A)** | `PK` / 3,259,422 B | `%PDF-1.4` / 12p / 589,867 B | 168 data rows | 파일 5줄 | 240 B | 전항목 True |

- **표의 `전항목 True` (2026-12-28 정정 메모)**: 이 열은 당시 작업 지시서대로 보고서에 `kW`·`kgCO2e`·`KEC`·`NFPC 103` 지표가 들어 있는지만 본 것이다(`kW`와 `kgCO2e`에는 합격 표시가 없었다). 적합 판정으로 읽으면 안 된다. 1단계 시점의 실행 파일로 같은 자동 설계 모델을 보면 NFPC 103은 소화배관이 없어 `판정 불가`였고(2단계 A부 뒤에는 소화배관이 생겨 `예비 계산 (판정 안 함)`으로 나온다), KEC는 가정값에서만 성립하는 `ok_on_assumed_values`다([Wave 7 수정 계획](./2026-12-28-wave7-correction-plan.md) 1단계).
- **코드 감사**: 신규/수정 Rust 13개 파일(`src/hvacload.rs`, `src/kecpanel.rs`, `src/nfpc.rs` 포함) UTF-8 BOM 0건, `TODO`/`FIXME`/`unimplemented!()` 0건.
- **배포**: 오너 지시 후 `13c05e2`로 재패키징·커밋·푸시 완료 (`cargo test` 210 passed / 0 failed / 18 ignored).

### 7.6 배포 시 정정 및 알려진 한계 (2026-12-28)

- **E2E 정정**: 최초 실증의 `datacenter_1f`·`hospital_1f`는 오피스 기본안과 산출물 크기가 바이트까지 같았다. `BimProgramBrief`에 `preset` 필드가 없어 JSON의 `"preset"` 키는 무시되고 오피스 기본안이 실행된다. 위 표의 두 행은 프리셋의 실제 치수·간격 값으로 다시 측정한 결과다. Wave 6 계획서의 두 행도 같은 증상(PDF 크기·지표 동일)이 있다.
- **단면 박스**: `src/view3d.rs:192` `fit_to_faces`가 모델 전체 범위(+200mm)로만 맞추고 범위 조절 UI(메뉴 `1034`~`1046`행)가 없어, 화면에서는 아무것도 잘리지 않는다. 면 단위로 숨길 뿐 절단면도 만들지 않는다.
- **히트맵**: `src/view3d.rs:227` `compute_heatmap_metrics`의 유속·압력손실·전압강하·공사비는 해석 엔진 결과가 아니라 고정 가정값 기반 근사치다(내재 탄소만 `hvacload` 결과 사용).
- 위 항목은 `13c05e2`에서 수정되지 않았으며, `13c05e2` 당시 4개 국어 README 87행의 기능 설명에는 이 한계가 적혀 있지 않았다. Wave 7 수정 1단계 뒤의 README 87행에는 단면 상자와 히트맵 한계가 적혀 있다.
