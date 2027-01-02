# PlanBOM Wave 5 차기 개발 로드맵 및 단계별 개발 계획서

- **작성일**: 2026-12-28
- **기준 커밋**: `planbom` `main` HEAD `693d508` (Wave 4 배포 완료)
- **상태**: 배포 완료 (`873b7d6`)
- **제약 준수**: 본 계획 수립 과정에서 `planbom` 저장소는 엄격히 읽기 전용으로 유지하였으며, 모든 UI/리포트 문구 설계는 NanumGothic 폰트 글리프 안전 규칙(한글, ASCII 영문/숫자 및 기본 ASCII 기호 `% + - / ( ) [ ] . , : = < > _`)을 준수합니다.

---

## 1. Post-Wave 4 (`693d508`) 현황 및 정밀 갭 진단

### 1.1 현재 누적 자산 인벤토리

| 항목 | 현황 (`693d508`) | 주요 파일 / 비고 |
| :--- | :--- | :--- |
| Rust 소스 모듈 | **53개** (`src/*.rs`) | `app.rs`(1,444), `autobim.rs`(1,799), `openbim.rs`(1,640), `nwlink.rs`(1,559), `aicli.rs`(1,422), `mcp.rs`(1,137), `planscript.rs`(1,139), `raster.rs`(1,123), `revdiff.rs`(1,101), `mepeng.rs`(999), `kestimate.rs`(974), `dxfout.rs`(948), `bimcheck.rs`(923), `nwqty.rs`(918), `stepout.rs`(464), `autoroute.rs`(338) 등 |
| 단위 테스트 | **161 passed / 0 failed / 18 ignored** | Wave 4 완료 기준 회귀 없음 |
| 내장 MCP 도구 | **18종** | `get_model_summary`, `list_elements`, `get_selection`, `select_elements`, `export_planscript`, `export_step`, `run_planscript`, `undo`, `redo`, `run_engineering_checks`, `get_bom_schedule`, `render_viewport_png`, `load_project`, `save_project`, `export_dxf`, `evaluate_bim_gates`, `run_auto_bim_macro`, `run_autonomous_bim` |
| PlanScript 명령 | **25+종** | `UNDO`, `REDO`, `HELP`, `LEVEL`, `WALL`, `DOOR`, `WINDOW`/`WIN`, `COLUMN`/`COL`, `ROOM`, `GRID`, `DUCT`, `PIPE`, `TRAY`, `EQUIP`, `TERMINAL`/`AT`, `SPRINKLER`/`SP`, `LIGHT`, `PANEL`, `DIM`, `TEXT`, `MOVE`, `RESIZE`/`SET`, `ARRAY`, `DELETE`/`DEL`, `AUTOROUTE`(DUCT/PIPE/TRAY), `AUTOSIZE` 등 |
| 출력/교환 포맷 | **9종+ 표준 납품 패키지** | `model.planbom`, `model.ifc`(IFC4), `model.step`, `issues.bcfzip`(BCF 2.1), `estimate.csv`, `estimate.c3r.xml`(조달청 C3R), `bim-verification-report.md`, `views/plan.png`, `views/iso3d.png`, DXF(`dxfout.rs`) |
| 외부 의존성(`Cargo.toml`) | **순수 Rust 중심** | `eframe 0.31.1`, `serde`, `serde_json`, `png 0.18`, `flate2 1`, `encoding_rs 0.8` (데스크톱: `rfd`, `ureq`, `native-tls`, `wgpu`; 웹: `wasm-bindgen`, `js-sys`, `web-sys`). 외부 C 라이브러리 의존 없음 |

### 1.2 Waves 1~4 이월·미결 항목 점검

기존 계획서(`docs/plans/2026-12-*.md`) 전수 검색 결과, 체크박스 `[ ]`로 남은 항목은 0건이나 아래 후속 과제가 Wave 5로 자연스럽게 이월됩니다.

- **`--auto-bim` 기본 품질 등급 미달**: `OfficeStandard` 프리셋 기준 `88.0/100 (B등급)`으로 `BimCheckConfig::default().min_pass_score = 90.0` 기준 `FAIL`.
- **프리셋 목표 점수 불일치**: `src/autobim.rs:130`의 `target_score: 80.0`은 통과로 판정하나, `src/bimcheck.rs`의 기본 `min_pass_score: 90.0`은 실패로 판정.
- **오프라인 규칙 폴백 vs 실연결 3-CLI 감사 추적**: 실제 3-CLI(`--live-cli`) 호출 이력, 도구 호출, 롤백 사유를 구조화해 남기는 `agent-trace.jsonl` 미구현.
- **단일 `.zip` 납품 번들러 미분리**: `src/openbim.rs` 내부의 `build_stored_zip()`(비공개 `fn`) 및 `crc32_ieee()`(공개 `pub fn`)가 BCF 2.1 전용으로 묶여 있음.

### 1.3 `88.0/100 (B등급) -> 95.0+ (A등급)` 감점 12점 정밀 분해

`target\release\bom_like_plan.exe --auto-bim <brief> --out $env:TEMP\planbom_w5_probe` 실행 결과(`Office-L1-MEP`, 9개 파일 생성 확인 후 임시 디렉토리 삭제 완료):

| 게이트 | 점수 / 가중치 | 판정 | 감점 | 결함 코드 · 요소 · 실측치 / 기준 | 코드 위치 및 근본 원인 |
| :--- | ---: | :---: | ---: | :--- | :--- |
| `G1_ARCH` 건축 공간/개구부 | 15.0 / 15.0 | PASS | 0.0 | 결함 0건 (벽체 8건) | `bimcheck.rs` `eval_gate1_arch` |
| `G2_CONN` MEP 연결성 | 15.0 / 15.0 | PASS | 0.0 | 미연결 단부 0개 (선형 96건) | `bimcheck.rs` `eval_gate2_connectivity` |
| `G3_CLASH` 3D 간섭/클리어런스 | 20.0 / 20.0 | PASS | 0.0 | 3D 간섭 0건 | `bimcheck.rs` `eval_gate3_clash` |
| **`G4_DUCT` 덕트 풍량/유속** | **9.0 / 15.0** | **FAIL** | **-6.0** | `DUCT_OVER_LIMIT` (WARN, -3.0 x 2)<br>- 덕트 `#72`: `v=11.32m/s, r=3.65Pa/m` (기준 `<=8.0m/s, <=1.5Pa/m`)<br>- 덕트 `#78`: `v=9.05m/s, r=2.39Pa/m` (기준 `<=8.0m/s, <=1.5Pa/m`) | `autobim.rs:998-1005` 오프라인 합성 루프에서 `apply_recommended_pipe_sizes`는 호출하나 **`AUTOSIZE DUCT` 자동 리사이징 패스가 누락**됨 |
| `G5_PIPE` 수배관 수리 계산 | 10.0 / 10.0 | PASS | 0.0 | 초과 0건 (단, **주의 48/48건** 잠재 리스크) | `bimcheck.rs` `eval_gate5_hydronics` |
| **`G6_TRAY_BWO` 트레이/슬리브** | **4.0 / 10.0** | **FAIL** | **-6.0** | `TRAY_VDROP_OVER` (WARN, -2.0 x 3)<br>- 트레이 `#163`: `5.34%` (기준 `<=5.00%`)<br>- 트레이 `#164`: `6.00%` (기준 `<=5.00%`)<br>- 트레이 `#165`: `6.35%` (기준 `<=5.00%`) | `autobim.rs`에 충전율(`over_count=0`)과 BWO(`누락 0`)는 해결되나, **장거리 간선 전압강하 자동 보정(케이블 굵기 상향 또는 피더 분할) 패스가 누락**됨 |
| `G7_IFC_COST` IFC4/원가 예산 | 15.0 / 15.0 | PASS | 0.0 | IFC4 왕복 `159/159`, `169,786,811원` | `bimcheck.rs` `eval_gate7_openbim_budget` |
| **합계** | **88.0 / 100.0** | **FAIL(기준90)** | **-12.0** | **총 결함 5건 (덕트 2 + 트레이 3)** | **2개 패스 추가로 즉시 100.0/100 (Grade A) 도달 가능** |

### 1.4 실무 설계·시공·납품 관점의 5대 격차

1. **다층 계통 부재**: 단층 기준 합성 중심 -> 다층 입상 샤프트·기계실 코어 연계, 복선 급/환기 덕트, 오배수 구배(`1/50~1/100`) 미지원.
2. **실시설계 벡터 PDF 도면 부재**: 래스터 `views/*.png` 및 DXF는 있으나, 도각·표제란·정척 축척(`1:50`, `1:100`)·다중 페이지(평면/계통도/일람표/범례) 벡터 PDF 플로터 없음.
3. **시공·법규 엔지니어링(스풀/소방/내진) 부재**: 정척 분할·피팅·스풀 번호 태깅(`spool-schedule.csv`), 방화댐퍼(`FD`), 스프링클러 반경(NFPC), KDS 내진 버팀대 산출 및 일위대가(`C3R`) 연동 없음.
4. **브라운필드 NWD/IFC Tie-In 라우팅 부재**: 기존 설비(링크된 NWD/IFC) 장애물 회피 및 지정 Tie-In 포인트 자동 접속, Gate 3의 레퍼런스 모델 간 간섭 `0건` 강제 검증 없음.
5. **웹 단일 ZIP 납품 및 스튜디오 시트 UX 부재**: 데스크톱 `--auto-bim`만 폴더로 9개 파일을 출력하며, 웹(`PlanBOM.html`) 원클릭 `.zip` 다운로드 및 시트/스풀 프리뷰 UI 없음.

---

## 2. Phase 1 — Grade-A(95+점) 다층 수직 샤프트·복선/배수구배 자율 BIM 합성 및 실연결 3-CLI 감사 트레이스

- **대상 모듈**: `src/autobim.rs`, `src/bimcheck.rs`, `src/planscript.rs`
- **목표**: `--auto-bim` 기본 품질 점수를 **88.0(B) -> 95.0+ (A등급)**으로 끌어올리고, 다층 입상 샤프트와 실연결 3-CLI 감사 트레이스를 완성.

### 2.1 88.0 -> 95.0+ (목표 100.0) 근본 해결 설계
- **`autobim.rs` 오프라인/자율 합성 후처리 보강**:
  1. `AUTOSIZE DUCT` 패스를 `macro_auto_mep_system` 직후 및 `evaluate_bim_gates` 직전에 호출해 유속(`<=8.0m/s`)·마찰손실(`<=1.5Pa/m`) 초과 덕트(`#72`, `#78` 등)를 자동으로 한 단계 이상 규격 상향 (`G4_DUCT`: `9.0 -> 15.0`, **+6.0점**).
  2. 트레이 전압강하 자동 보정 패스(`auto_adjust_tray_voltage_drop`) 추가: `vdrop_pct > 5.0%`인 간선 트레이에 대해 케이블 규격 상향 또는 중간 피더 분기를 적용해 `#163~#165` 전압강하를 기준치 이하로 해소 (`G6_TRAY_BWO`: `4.0 -> 10.0`, **+6.0점**).
  3. `OfficeStandard` 프리셋의 `target_score` 기본값을 `80.0`에서 `90.0`으로 정렬해 `bimcheck.rs`의 `min_pass_score = 90.0`과 기준 일관성 확보.

### 2.2 다층 수직 샤프트·복선 덕트·배수 구배 규칙
- **층간 Riser 자동 정렬**: 기준층 코어 좌표를 고정해 상·하층 수직 입상 덕트/배관/트레이(PS/EPS/AD)를 자동 생성·연결.
- **복선 덕트/배관**: 급기(SA)/환기(RA) 복선 덕트, 공급(CHWS/HWS)/환수(CHWR/HWR) 평행 배관 이격거리 자동 확보.
- **오배수 구배**: `PipeSys::Sanitary` 구간에 대해 `1/50 ~ 1/100` 기울기를 자동 계산하고 역구배 발생 시 `G5_PIPE` 경고로 검출.

### 2.3 `--live-cli` 실증 하니스 및 `agent-trace.jsonl` 명세
- 각 반복(Iteration)마다 한 줄의 JSON 레코드(JSONL)로 출력:
  - `ts`, `iteration`, `stage`, `cli`, `tool_name`, `planscript_preview`, `score_before`, `score_after`, `accepted`, `rollback_reason`, `visual_audit_verdict`, `elapsed_ms`.
- `--auto-bim` 산출물에 `agent-trace.jsonl`을 추가해 에이전틱 수정·롤백 전 과정을 감사 가능하게 보존.

---

## 3. Phase 2 — 순수 Rust 다중 페이지 벡터 PDF 실시설계 도면 플로터 및 수직 계통도(Riser Diagram) 엔진

- **신규 모듈**: `src/pdfplot.rs` (순수 Rust, `std::fs` 비의존 -> 데스크톱·`--auto-bim`·`wasm32` 공통)
- **의존성 전략**: `Cargo.toml`에 외부 C 라이브러리 추가 없이 순수 Rust로 PDF 1.4/1.7 오브젝트·크로스레퍼런스(`xref`)·스트림(`FlateDecode`는 기존 `flate2 = "1"` 재사용!)을 직접 직렬화.

### 3.1 시트 규격 및 도면 요소
- **용지/축척**: ISO A1 (`841x594mm`), A3 (`420x297mm`) 도각 및 우하단 표제란(프로젝트명, 도면번호, 축척, 일자, 리비전, 승인란). 정척 축척 `1:50`, `1:100`, 자동 fit 옵션.
- **선가중치/레이어**: 건축 벽체(굵게), 덕트/배관(중간), 트레이/중심선(가늘게), 치수/주석(극세선) 매핑.
- **자동 주석**: 관경(`DN`), 덕트 규격(`WxH`), 풍량(`CMH`), `BOP`(배관 하단고), `FL+`(바닥 기준고) 태그 자동 배치.

### 3.2 다중 페이지 구성
1. **층별 평면도**: 건축 밑그림 + MEP 레이어 + 치수선 + 도각/표제란.
2. **수직 계통도(Riser Diagram)**: 입상 샤프트 기준 층간 레벨선, 장비-배관-트레이 수직 연결 다이어그램.
3. **장비/물량 일람표**: `schedule.rs` / `kestimate.rs` 요약 테이블.
4. **범례 및 일반 사항**: 선종/기호/약어 설명.

### 3.3 한글/NanumGothic 폰트 렌더링 호환 전략
- **대안 비교**: (A) Base-14 PDF 폰트(`Helvetica`)는 한글 깨짐, (B) Type0/CIDFontType2 TTF 임베드는 파일 크기가 커지나 선명한 텍스트 검색 가능, (C) 벡터 스트로크 아웃라인은 용량 예측 가능.
- **확정안**: 영문/숫자/기호(`ASCII` NanumGothic 안전 문자셋)는 경량 스트림으로 출력하고, 한글 도면 타이틀·범례·표제란은 **NanumGothic TTF 부분집합 임베드(Type0 + Identity-H)** 우선 지원, 폰트 파일 미존재(또는 초경량 웹 모드) 시 ASCII/영문 라벨 폴백으로 깨짐 없는 출력을 보장.

---

## 4. Phase 3 — 패브리케이션 스풀(Spool)·피팅 정척 분할 및 소방(NFPC)·내진(KDS) 엔지니어링·일위대가 연동

- **신규/대상 모듈**: `src/fabspool.rs` (신규), `src/kestimate.rs` (연동)

### 4.1 정척 분할 및 피팅/스풀 자동 생성
- **정척 분할**: 배관 기본 `6,000mm`(옵션 `4,000mm`), 덕트 `1,200mm`(옵션 `1,500mm`) 기준으로 직관부를 분할하고 이음/플랜지 수량을 산출.
- **피팅 자동 인식**: 선형 교차·방향 전환·규격 변경 지점에서 엘보(90/45도), 티(Tee), 레듀서(Reducer), 댐퍼(VD/FD), 밸브를 자동 인식·생성.
- **스풀 번호 태깅**: `SP-{LEVEL}-{SYS}-{SEQ}` 체계로 태깅하고 `spool-schedule.csv` 내보내기 제공.

### 4.2 소방(NFPC)·내진(KDS) 자동 검증 및 산출
- **방화댐퍼(`FD`)**: 방화구획 벽체 관통 덕트 지점에 `FD` 자동 배치·누락 검출.
- **스프링클러 배치(NFPC)**: `Kind::Sprinkler` 간 반경/커버리지 공백 영역 검사.
- **내진 버팀대(KDS)**: 일정 구경/길이 이상 배관·덕트·트레이에 횡방향/종방향 내진 버팀대 수량 자동 산출.

### 4.3 한국형 3분할 일위대가 및 조달청 C3R 연동
- 산출된 피팅/스풀/방화댐퍼/내진 버팀대 물량을 `kestimate.rs` 재료비·노무비·경비 3분할 일위대가에 자동 합산하고 `estimate.c3r.xml`에 품목 행으로 반영.

---

## 5. Phase 4 — 브라운필드 NWD/IFC 레퍼런스 기반 Tie-In 자동 라우팅 및 복합 간섭 검증

- **대상 모듈**: `src/nwlink.rs`, `src/autoroute.rs`, `src/bimcheck.rs`

### 5.1 기존 설비 장애물 회피 & Tie-In 라우팅
- `nwlink.rs` 및 IFC4 링크 모델에서 기존 설비 AABB/솔리드 바운딩 박스를 추출해 `autoroute::ObstacleBox`로 변환.
- 사용자가 지정한 기존 설비 Tie-In 포인트 좌표까지 지정 보호 이격거리(예: `100~150mm`)를 유지하며 우회·접속하는 A* 자동 라우팅 규칙 추가.

### 5.2 Gate 3 복합 간섭 검증 강화
- `bimcheck.rs` `eval_gate3_clash`의 `clash::find(&own, &[], ...)` 호출을 링크된 레퍼런스 솔리드(`&ref_solids`)를 포함하도록 확장.
- 레퍼런스 모델과의 하드 간섭 발생 시 `CLASH_REF_LINK`(CRITICAL)로 기록하고 간섭 `0건`을 통과 조건으로 강제.

---

## 6. Phase 5 — 단일 `.zip` 표준 납품 번들러(웹 WASM & 배치 CLI 공통) 및 스튜디오 시트/스풀 프리뷰 UX

- **신규/대상 모듈**: `src/ziputil.rs` (신규 공용 유틸), `src/openbim.rs` (리팩터링), `src/autobim.rs` (웹/CLI 번들링), `src/platform.rs` (브라우저 Blob 다운로드)

### 6.1 `openbim.rs` Stored ZIP / CRC-32 공용화
- `src/openbim.rs:1282`의 `pub fn crc32_ieee(data: &[u8]) -> u32`와 `1314`의 `fn build_stored_zip(entries: &[(&str, Vec<u8>)]) -> Vec<u8>`를 신규 `src/ziputil.rs`로 분리·공개(`pub fn build_stored_zip`)하여 외부 크레이트 추가 없이 BCF 2.1(`.bcfzip`)과 표준 납품 번들(`.zip`)이 함께 재사용.

### 6.2 단일 `.zip` 납품 패키지 구성
- `.planbom`, `.pdf`(다중 페이지 벡터 도면), `.dxf`, `.ifc`, `.step`, `.bcfzip`, `.c3r.xml`, `estimate.csv`, `spool-schedule.csv`, `views/plan.png`, `views/iso3d.png`, `bim-verification-report.md`, `agent-trace.jsonl`.
- 데스크톱 `--auto-bim`은 기존 폴더 출력과 함께 `--zip` 옵션으로 단일 `.zip` 생성, 웹(`PlanBOM.html`)에서는 동일 바이트 버퍼를 브라우저 다운로드로 원클릭 제공.

### 6.3 스튜디오 UI 시트/스풀 미리보기 UX
- `autobim.rs` 스튜디오 창 내에 탭(`도면 시트` / `스풀 목록` / `감사 트레이스`) 추가.
- 모든 버튼·배지·테이블 헤더는 NanumGothic 글리프 안전 문자(한글, ASCII 영문/숫자, 기본 기호)만 사용.

---

## 7. 우선순위 추천, Orca 3-Tier 병렬 구현 DAG, 품질 게이트 및 체크리스트

### 7.1 Quick Win vs Strategic 우선순위 및 착수 옵션

| 구분 | 포함 Phase | 효과 및 난이도 | 권장 순서 |
| :--- | :--- | :--- | :--- |
| **Quick Win** | Phase 1 (88 -> 95+ 보정, `agent-trace.jsonl`), `ziputil.rs` 분리(Phase 5 기반) | 소규모 변경으로 즉시 Grade-A 달성 및 ZIP 공용화 기반 확보 | **1순위 (즉시 착수)** |
| **Core Value** | Phase 2 (`pdfplot.rs` 벡터 PDF), Phase 3 (`fabspool.rs` 스풀/소방/내진 + C3R) | 실시설계 도면 및 시공 물량/원가 상품성 대폭 상승 | **2순위** |
| **Strategic** | Phase 4 (NWD/IFC Tie-In + 레퍼런스 간섭 0건), Phase 5 (웹 ZIP + 스튜디오 프리뷰) | 리모델링/브라운필드 실무 시장 대응 및 웹 납품 완성 | **3순위** |

- **단계별 착수(권장)** vs **전체 Wave 5 일괄 착수**: Quick Win(Phase 1 + `ziputil.rs`)을 먼저 머지해 `--auto-bim` 95+ A등급을 고정한 뒤, 파일 소유권이 완전히 분리된 Phase 2~4를 병렬 실행하고 Phase 5에서 통합·검증하는 방식을 권장합니다.

### 7.2 Orca 3-Tier 병렬 구현 DAG

| Tier | 작업 단위 | 소유 파일 (겹침 없음) | 선행 조건 |
| :---: | :--- | :--- | :--- |
| **Tier 1** | W5-1A: Grade-A 보정 + 다층 샤프트/구배 + 감사 트레이스 | `src/autobim.rs`, `src/bimcheck.rs`, `src/planscript.rs` | 없음 |
| **Tier 1** | W5-1B: 순수 Rust 벡터 PDF 플로터 | `src/pdfplot.rs` (신규) | 없음 |
| **Tier 1** | W5-1C: 스풀/피팅/소방/내진 엔진 | `src/fabspool.rs` (신규) | 없음 |
| **Tier 1** | W5-1D: 공용 Stored ZIP 유틸 | `src/ziputil.rs` (신규), `src/openbim.rs` | 없음 |
| **Tier 2** | W5-2A: 스풀/내진 -> C3R 일위대가 연동 | `src/kestimate.rs` | W5-1C |
| **Tier 2** | W5-2B: NWD/IFC Tie-In 라우팅 + Gate 3 레퍼런스 간섭 | `src/nwlink.rs`, `src/autoroute.rs`, `src/bimcheck.rs` | W5-1A |
| **Tier 2** | W5-2C: 단일 ZIP 번들러 + 웹 다운로드 + 스튜디오 UX | `src/autobim.rs`, `src/platform.rs`, `src/main.rs` | W5-1A, W5-1B, W5-1C, W5-1D |
| **Tier 3** | W5-3: E2E QA · `web/PlanBOM.html` 재빌드 · 문서 동기화 | 테스트/리포트/README | Tier 2 전체 |

### 7.3 5대 품질 게이트 및 Wave 5 E2E 인수 기준

1. **품질 게이트 1 (컴파일/테스트)**: `cargo test` 전체 통과(0 failed) 및 `wasm32` 타겟 빌드 성공.
2. **품질 게이트 2 (Grade-A 자율 설계)**: `--auto-bim` E2E 실행 시 **95.0/100 이상 (A등급)** 및 `bim-verification-report.md` 판정 `PASS`.
3. **품질 게이트 3 (벡터 PDF 검증)**: 생성된 PDF가 유효한 헤더(`%PDF-1.4`/`1.7`), `xref`, 다중 페이지(평면/계통도/일람표/범례)를 포함.
4. **품질 게이트 4 (스풀/내진/브라운필드)**: `spool-schedule.csv` 생성, `estimate.c3r.xml` 반영, NWD/IFC 레퍼런스 간섭 `0건`.
5. **품질 게이트 5 (단일 ZIP 무결성)**: 생성된 `.zip` 내부 모든 엔트리의 IEEE CRC-32 검증 일치.

### 7.4 리스크 및 완화 전략

| 리스크 | 영향 | 완화 전략 |
| :--- | :---: | :--- |
| PDF 한글 폰트 임베드 시 WASM 번들 용량 증가 | 중 | 부분집합 임베드 또는 ASCII 안전 라벨 폴백 옵션 제공 |
| 다층/복선 합성으로 인한 연산 시간 증가 | 저 | 오프라인 합성 단계에서 층별 캐시 및 변경 구간만 재평가 |
| NWD 대용량 레퍼런스 장애물 변환 시 메모리 부담 | 중 | AABB/단순화 바운딩 박스 기반 1차 필터링 후 정밀 간섭 검사 |

### 7.5 Phase 1~5 실행 체크리스트

- [x] **Phase 1**: `autobim.rs`에 `AUTOSIZE DUCT` 및 트레이 전압강하 자동 보정 패스 추가, `target_score = 90.0` 정렬
- [x] **Phase 1**: 다층 입상 샤프트·복선 덕트/배관·오배수 구배(`1/50~1/100`) 규칙 구현
- [x] **Phase 1**: `--live-cli` 실증 하니스 및 `agent-trace.jsonl` 출력 구현
- [x] **Phase 2**: `src/pdfplot.rs` 순수 Rust PDF 1.4/1.7 벡터 엔진 및 다중 페이지 시트(평면/계통도/일람표/범례) 구현
- [x] **Phase 2**: NanumGothic 호환 폰트 렌더링 전략(부분집합 임베드 + ASCII 폴백) 적용
- [x] **Phase 3**: `src/fabspool.rs` 정척 분할·피팅·스풀 번호(`spool-schedule.csv`) 및 소방(`FD`, NFPC)·내진(KDS) 산출 구현
- [x] **Phase 3**: `src/kestimate.rs` 및 `estimate.c3r.xml`에 스풀/피팅/방화댐퍼/내진 버팀대 일위대가 연동
- [x] **Phase 4**: `nwlink.rs` / `autoroute.rs` 기존 설비 장애물 회피 및 Tie-In 자동 라우팅 구현
- [x] **Phase 4**: `bimcheck.rs` Gate 3에 링크 레퍼런스 모델 간섭 `0건` 검증 규칙 추가
- [x] **Phase 5**: `src/ziputil.rs` 분리 및 `openbim.rs` 리팩터링(Stored ZIP + IEEE CRC-32 공용화)
- [x] **Phase 5**: 웹(`PlanBOM.html`) 및 배치 CLI 단일 `.zip` 납품 번들러, 스튜디오 시트/스풀 프리뷰 UX 구현

### 7.6 Grade-A E2E 실증 결과 (2026-12-28)

- **단일층/다층(`levels=1`, `levels=3`) `--auto-bim` 배치 실행**: 종료 코드 `0`, 총점 **100.0 / 100.0 (Grade A)**, 총 결함 `0건` (반복 1회)
- **7대 게이트**: 건축 공간 `15.0/15.0`, MEP 연결성 `15.0/15.0`, 3D 간섭 `20.0/20.0`(내부 0 / 링크 0), 덕트 풍량/유속 `15.0/15.0`(과속 0), 수배관 수리 `10.0/10.0`(초과 0), 트레이/BWO `10.0/10.0`(과충전 0 / 누락 0), IFC4 왕복/원가 `15.0/15.0`(154/154, 192,823,861원)
- **12종 산출물 + `delivery-package.zip`**: 전량 생성 확인 (`drawings.pdf` `%PDF-1.4` 4페이지 49,316 bytes, `estimate.c3r.xml` 피팅/FD/내진 포함 7,876 bytes, `spool-schedule.csv` 15,690 bytes, `agent-trace.jsonl` 유효 JSONL 1줄, `delivery-package.zip` PK 헤더 12개 엔트리 828,459 bytes)
