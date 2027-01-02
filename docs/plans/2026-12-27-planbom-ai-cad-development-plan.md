# PlanBOM 차세대 AI CAD/BIM 개발 계획서

- **작성일**: 2026-12-27
- **상태**: 배포 완료 (`5795bd1`)
- **근거 문서**: [2026-12-27-solidcraft-hoduai-benchmark-analysis.md](./2026-12-27-solidcraft-hoduai-benchmark-analysis.md)
- **기반 인프라**: `planbom` (순수 Rust + `egui` + WASM 단일 HTML, `claude`·`codex`·`agy` 3종 CLI 연동 완료 `8b5dd8d`)
- **안전 원칙**: 본 계획 수립 시점에는 `src/` 소스 코드를 수정하지 않으며, 각 Phase 구현 시 `cargo test` · `wasm32` 체크 · `web/build-web.ps1` 검증을 통과해야 한다.

---

## 1. 비전 및 핵심 아키텍처

> **"읽기 전용 AI 검토를 넘어, 말과 명령어로 작도·수정하고, 3종 AI 에이전트(Claude·Codex·Antigravity)와 MCP가 간섭·풍량·뷰포트를 자가 검증하며, 실측 물량(BOM)까지 즉시 산출하는 하이브리드 AI MEP/건축 CAD"**

### 핵심 아키텍처 원칙
1. **단일 결정론적 명령 계층 (`PlanScript`)**: GUI 리본, 하단 명령줄, 인앱 AI 코파일럿, 내장 MCP 서버가 모두 동일한 트랜잭션 명령 실행기를 호출한다.
2. **투명성 & 하이브리드 제어**: AI가 생성한 모든 작도는 명령줄 Echo와 반투명 고스트 프리뷰(Diff)를 거치며, 적용 후에도 단일/다중 Undo와 마우스 수동 편집으로 자연스럽게 이어진다.
3. **실측 BOM 무결성 보존**: AI는 배치·라우팅·부자재 누락 보완을 담당하되, 최종 물량(수량·길이·면적·중량)은 항상 도면 지오메트리 실측값으로 재계산한다.
4. **WASM 오프라인 단일 HTML 호환**: 명령 엔진(`planscript.rs`)·고스트 프리뷰·파라메트릭 부품은 순수 Rust로 구현해 웹판(`PlanBOM.html`)에서도 100% 동작시키고, MCP stdio/HTTP 및 로컬 CLI 프로세스 호출만 `#[cfg(not(target_arch = "wasm32"))]`로 분기한다.

---

## 2. 로드맵 및 선행 의존성 DAG

```mermaid
flowchart LR
    P1["Phase 1: PlanScript DSL & 명령줄 콘솔"] --> P2["Phase 2: Text-to-MEP 코파일럿 & 고스트 프리뷰"]
    P1 --> P3["Phase 3: 내장 MCP 서버 & 시각 자가 검증 루프"]
    P1 --> P4["Phase 4: 파라메트릭 부품 & 덕트 판금 정밀 BOM"]
    P2 --> P5["Phase 5: 3종 CLI 자율 설계 파이프라인"]
    P3 --> P5
    P4 --> P5
```

| Phase | 핵심 목표 | Impact | Effort | 선행 의존성 |
| :--- | :--- | :---: | :---: | :--- |
| **Phase 1** | 결정론적 CAD 명령 DSL(`PlanScript`) & 하단 명령줄 콘솔 | 최상 | 중 | 없음 (기반 계층) |
| **Phase 2** | 대화형 Text-to-MEP 코파일럿 & 고스트 프리뷰(Diff) | 최상 | 중 | Phase 1 |
| **Phase 3** | 내장 MCP 서버 & 뷰포트/엔지니어링 자가 검증 루프 | 상 | 중~상 | Phase 1 |
| **Phase 4** | 파라메트릭 부품(`parts.rs`) & 덕트 판금(Sheet Metal) 물량 정밀화 | 상 | 상 | Phase 1 |
| **Phase 5** | 3종 CLI 역할 분담 자율 설계 E2E 파이프라인 | 최상 | 중 | Phase 2, 3, 4 |

---

## 3. 단계별 상세 기술 명세

### Phase 1 — 결정론적 CAD 명령 DSL(`PlanScript`) & 하단 명령줄 콘솔 (호두AI 벤치마크)

- **목표**: 모든 핵심 작도/편집 액션을 텍스트 명령으로 표현하고, 트랜잭션 단위 Undo/Redo와 실시간 명령줄 Echo를 제공한다.
- **신규/수정 대상 파일**:
  - `src/planscript.rs` (신규): Lexer/Parser, AST(`PlanCmd`), 실행기(`exec_batch`), 트랜잭션 스냅샷/롤백.
  - `src/cmdbar.rs` (신규): 하단 도킹 명령줄 UI(자동완성, 히스토리 `↑/↓`, AI/사용자 실행 구분 Echo 로그).
  - `src/model.rs`: 명령 실행용 결정론적 ID 부여 및 상태 델타(`StepDelta`) 반환 헬퍼 추가.
  - `src/app.rs`, `src/panels.rs`, `src/main.rs`: `PlanScript` 히스토리/Undo 스택 필드 및 하단 `cmdbar` 패널 연결.
- **명령 문법 예시 (`PlanScript` v1)**:
  ```text
  LEVEL "2F" elev=3600
  WALL p1=(0,0) p2=(12000,0) h=3600 t=200 id="W-01"
  EQUIP type="AHU" pos=(2000,1500,2800) flow_cmh=4800 tag="AHU-2F-01"
  TERMINAL type="DIFFUSER" pos=(6000,3000,2700) flow_cmh=600 tag="D-01"
  DUCT from=(2000,1500,2800) to=(6000,1500,2800) w=600 h=400 mat="GI" id="DT-01"
  PIPE from=(1000,1000,2600) to=(8000,1000,2600) dn=50 sys="CW" id="PP-01"
  MOVE id="W-01" dx=0 dy=500
  RESIZE id="DT-01" w=700 h=400
  ARRAY id="D-01" count=4 dx=2500 dy=0
  DELETE id="PP-01"
  ```
- **정량 수용 기준**:
  - 핵심 10종 명령(`LEVEL`, `WALL`, `DUCT`, `PIPE`, `EQUIP`, `TERMINAL`, `MOVE`, `RESIZE`, `ARRAY`, `DELETE`) 파싱·실행·롤백 단위 테스트 100% 통과.
  - 100줄 배치 스크립트 실행 시간 < 50ms, 단일 `UNDO`로 배치 전체가 원본 상태로 완전 복원.
  - `wasm32-unknown-unknown` 빌드 경고 0건.
- **체크리스트**:
  - [x] `planscript.rs` 명령 스키마 및 파서 구현
  - [x] 트랜잭션 단위 Undo/Redo 및 `StepDelta` 요약 출력
  - [x] 하단 `cmdbar.rs` UI 및 단축키(`Ctrl+L` 포커스) 연동
  - [x] 리본 주요 작도 버튼 실행 시 명령줄 Echo 기록

---

### Phase 2 — 대화형 Text-to-MEP 코파일럿 & 고스트 프리뷰 (호두AI + 3종 CLI 결합)

- **목표**: 자연어 지시를 기존 `aicli.rs`의 3종 CLI로 전달해 `PlanScript` 시퀀스를 생성하고, 도면 위 반투명 고스트 프리뷰(Diff) 승인 후 즉시 반영한다.
- **신규/수정 대상 파일**:
  - `src/aicopilot.rs` (신규): 인앱 대화 패널, 프롬프트+현재 도면 요약 컨텍스트 조합, `PlanScript` 블록 추출, 승인/거절/단계별 적용 UI.
  - `src/plan.rs`, `src/view3d.rs`: 고스트 프리뷰 레이어(신규: 녹색 반투명, 수정: 주황 점선, 삭제: 적색 X) 렌더링.
  - `src/aicli.rs`: 읽기 전용 `PlanScript` 생성용 시스템 프롬프트 헬퍼 및 문법 오류 재시도 1회 지원.
- **실무 자동 설계 시나리오**:
  1. *"공조기(AHU-2F-01)에서 모든 디퓨저까지 등마찰 기준으로 메인·가지 덕트를 자동 배관해줘"*
  2. *"간섭이 발생한 3곳의 덕트 높이를 우회 경로(+300mm)로 수정해줘"*
  3. *"2층 복도 남측 벽을 500mm 이동하고 연결된 디퓨저 간격을 균등 재정렬해줘"*
- **안전장치**:
  - AI 출력은 파싱·검증(좌표 NaN/범위, 미정의 ID 참조, 음수 치수) 통과 전까지 **실제 모델 상태를 절대 변경하지 않는다.**
  - 적용 버튼 클릭 시 단일 Undo 트랜잭션으로 커밋.
- **정량 수용 기준**:
  - 잘못된 명령줄 포함 AI 응답 시 모델 무변경 상태 유지 및 오류 라인 리포트 표시.
  - 승인 후 `UNDO` 1회로 AI 배치 전체 롤백 가능.
- **체크리스트**:
  - [x] `aicopilot.rs` 대화 패널 및 `PlanScript` 추출기 구현
  - [x] 2D(`plan.rs`)/3D(`view3d.rs`) 고스트 프리뷰 오버레이 구현
  - [x] 단계별 실행(Step-by-Step) 및 전체 적용/취소 UX 완성

---

### Phase 3 — PlanBOM 내장 MCP 서버 & 시각·엔지니어링 자가 검증 루프 (SolidCraft 벤치마크)

- **목표**: 외부 `claude`·`codex`·`agy` 에이전트가 JSON-RPC 2.0 MCP 프로토콜로 PlanBOM을 직접 조회·편집하고, 간섭·풍량·2D/3D 뷰포트 PNG 스냅샷을 눈으로 확인해 스스로 교정(Self-Healing)하게 만든다.
- **신규/수정 대상 파일**:
  - `src/mcp.rs` (신규, `#[cfg(not(target_arch = "wasm32"))]`): stdio JSON-RPC 2.0 서버(`initialize`, `tools/list`, `tools/call`) 및 `--mcp-headless` / `--mcp-connect` 실행 분기.
  - `src/main.rs`: CLI 인자 파싱(`--mcp`, `--in <file>`, `--http 127.0.0.1:<port>`).
  - `src/raster.rs`: 오프스크린 2D 평면/3D 아이소메트릭 PNG 인메모리 캡처 함수 노출.
  - `src/clash.rs`, `src/airflow.rs`, `src/drawcheck.rs`: JSON 구조화 진단 리포트 반환 헬퍼.
- **노출할 핵심 MCP 도구(Tools) 목록**:
  - `planbom_get_model`: 층·벽·장비·덕트·배관 요약 및 현재 BOM 수량 조회
  - `planbom_execute_script`: `PlanScript` 배치 실행 및 `StepDelta` 반환
  - `planbom_undo` / `planbom_redo`: 트랜잭션 롤백/재실행
  - `planbom_check_clash`: `clash.rs` 간섭 좌표·침투 깊이 목록 JSON 반환
  - `planbom_check_airflow`: `airflow.rs` 등마찰 풍속·압력손실 이상 구간 반환
  - `planbom_check_drawing`: `drawcheck.rs` 도면 정합성 경고 반환
  - `planbom_capture_view`: `raster.rs` 기반 2D/3D 뷰포트 PNG(base64 또는 로컬 임시 경로) 반환
- **보안 모델 (SolidCraft 준용)**:
  - HTTP 모드 사용 시 루프백(`127.0.0.1`) 전용 바인딩 및 OS 엔트로피 Bearer 토큰 필수.
  - 파일 읽기/쓰기는 허용 워크스페이스 디렉토리 내로 제한.
- **정량 수용 기준**:
  - `claude` 또는 `codex`가 `--mcp` 연결 후 `planbom_execute_script` → `planbom_check_clash` → `planbom_capture_view` 루프를 최소 1회 완주하고 간섭 0건 달성.
- **체크리스트**:
  - [x] `mcp.rs` stdio JSON-RPC 2.0 프로토콜 핸들러 구현
  - [x] 7종 핵심 도구 스키마 및 핸들러 연결
  - [x] `raster.rs` 오프스크린 PNG 캡처 및 base64 반환
  - [x] MCP 프로토콜 통합 테스트 추가

---

### Phase 4 — 파라메트릭 부품 히스토리(`parts.rs`) · 덕트 판금(Sheet Metal) 물량 정밀화

- **목표**: SolidCraft의 파라메트릭·판금 워크플로를 MEP 실무에 맞게 도입하여, 치수 변경 시 관련 형상과 제작·자재 물량이 자동 갱신되도록 고도화한다.
- **신규/수정 대상 파일**:
  - `src/parts.rs`: 치수 파라미터 테이블(`width`, `height`, `thickness`, `insulation_t`, `flange_type`) 및 의존 피처 재빌드 구조 확장.
  - `src/cadqty.rs`, `src/schedule.rs`: 직관/엘보/티/레듀샤 판금 **전개 면적(㎡)**, 규격별 철판 두께(예: 0.5t~1.2t), **중량(kg)**, 플랜지·행거·보강재 자동 산출.
  - `src/dxfout.rs`: 전개도(Flat Pattern) 레이어 옵션 DXF 내보내기 및 IFC/STEP 확장 인터페이스 준비.
- **정량 수용 기준**:
  - 덕트 폭/높이 1개 파라미터 변경 시 연결된 피팅 전개 면적·철판 중량·BOM 집계가 즉시 일치 갱신.
  - 단위 테스트로 표준 직관·90° 엘보 전개 면적 계산 오차 < 0.5% 검증.
- **체크리스트**:
  - [x] `parts.rs` 파라미터 테이블 및 재계산 파이프라인 확장
  - [x] 덕트/피팅 판금 전개 면적·중량·부자재 계산식 구현 (`autoroute.rs`)
  - [x] `dxfout.rs` 판금 전개도 레이어 출력 옵션 추가

---

### Phase 5 — 3종 CLI 에이전트 역할 분담 자율 설계 파이프라인 고도화

- **목표**: 기존 `aiauto.rs`의 읽기 전용 3종 CLI 병렬 검토를 Phase 1~4의 쓰기·검증·시각 피드백 도구와 결합해 E2E 자율 설계 루프로 완성한다.
- **역할 분담 흐름**:
  1. **Claude CLI (설계자)**: 요구사항과 도면 컨텍스트를 읽고 공간 배치·덕트/배관 라우팅 `PlanScript` 초안 작성.
  2. **Codex CLI (수치/규격 검증자)**: `clash.rs`·`airflow.rs`·`drawcheck.rs` 결과를 검증하고 풍속 초과/간섭 구간을 수정하는 `PlanScript` 패치 도출.
  3. **Antigravity CLI (시각/시공성 합의자)**: `raster.rs` 뷰포트 캡처 이미지와 두 에이전트의 결과를 교차 대조해 시공성·유지보수 공간을 점검하고 최종 합의안 및 실측 BOM 확정 리포트 생성.
- **신규/수정 대상 파일**:
  - `src/aiauto.rs`: `PlanScript` 제안 모드, 자동 검증 재시도 루프(최대 N회), 고스트 프리뷰 일괄 전달 버튼 추가.
  - `src/aibom.rs`: 확정된 형상에서 실측 BOM 강제 재계산 및 변경 전/후 물량 증감(Delta) 비교 표.
- **정량 수용 기준**:
  - 단일 목표("2F 공조 배관 자동 설계 및 간섭 0건 확정") 실행 시 Claude → Codex → Antigravity 파이프라인이 UI 블로킹 없이 완료되고, 고스트 프리뷰·검증 요약·실측 BOM 증감표가 동시 출력.
- **체크리스트**:
  - [x] `aiauto.rs`에 설계→검증→시각 합의 상태 머신 추가
  - [x] 최대 재시도 횟수 및 사용자 중간 개입/중단(Cancel) 버튼 구현
  - [x] `aibom.rs` 전/후 물량 Delta 리포트 연동
  - [x] 전체 회귀 테스트(`cargo test`), `wasm32` 체크, 릴리스 빌드 최종 검증


## Phase 4·5 최종 연동 및 5대 품질 게이트 결과 (2026-12-27)
- **완료 모듈**:
  1. `src/aibom.rs`: `autoroute::duct_sheet_metal_spec` 기반 두께 게이지별(`0.5T`~`1.2T`) 아연도금강판(`kg`, 전개 면적/이음 여유율 12% 근거) 및 덕트 연결 플랜지(`EA`) BOM 초안 자동 산출 연동 (`sheet_metal_tests::rule_draft_includes_sheet_metal_and_flanges_for_ducts` 통과)
  2. `src/dxfout.rs`: `M-DUCT-SHEET` 레이어 텍스트 엔티티(예: `0.6T 11.2m2 52.8kg`) 출력 연동 (`dxfout::tests::dxf_exports_duct_sheet_metal_layer` 통과)
  3. `src/options.rs`: 데스크톱 환경 설정 AI 연동 영역에 `MCP 설정 JSON 복사` (`Copy MCP Config JSON`) 버튼 추가 (클립보드 복사 및 완료 안내, 나눔고딕 글리프 범위 내 문자만 사용)
  4. `src/aicopilot.rs`: `BeforeAfterDelta`(요소 수, 판금 면적/중량, 간섭, 미연결 끝단), `SandboxScore`/`is_better_candidate` 자가 교정 비교 로직, `3종 CLI 자율 설계` 토글, 실행 중 `중단 (Cancel)` 버튼, 4단계 백그라운드 루프 연동 (`computes_before_after_delta_with_sheet_metal`, `self_healing_picks_lower_score_candidate` 통과)
- **5대 품질 게이트**:
  1. `cargo test`: **126 passed; 0 failed; 18 ignored** (경고 0건)
  2. NWD 12종 Fast Gate (`nwd::check::figures_of_real_files -- --ignored`): **1 passed; 0 failed** (0.31s)
  3. `cargo build --release`: **성공** (경고 0건)
  4. `cargo check --target wasm32-unknown-unknown`: **성공** (경고 0건)
  5. `git status --short` / `git diff --stat`: 임시 파일 없음 확인 (커밋·푸시 보류)
