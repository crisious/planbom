# SolidCraft · 호두AI CAD 심층 조사 및 기획 벤치마크 분석서

- **작성일**: 2026-12-27
- **목적**: 오픈소스 파라메트릭 3D CAD **SolidCraft**(`tangency-labs/solidcraft`)와 대화형 웹 CAD **호두AI CAD**(`AI 호두캐드` / '호두의 AI 분석실')를 심층 분석하고, PlanBOM(`planbom`)의 현재 역량과 대조하여 차세대 AI CAD/BIM 기획 요소를 도출한다.
- **안전 원칙**: 본 분석은 읽기 전용 조사이며 `src/` 소스 코드는 수정하지 않았다.

---

## 1. SolidCraft (`tangency-labs/solidcraft`) 심층 분석

### 1.1 프로젝트 개요 및 기술 스택
- **저장소**: `tangency-labs/solidcraft` (Rust, Stars ~23,059, MIT / Apache-2.0)
- **핵심 토픽**: `3d-modeling`, `brep`, `cad`, `egui`, `mcp`, `parametric-cad`, `rust`, `step`, `wasm`
- **멀티 타깃 구조 (`apps/`)**:
  - `solidcraft`: 데스크톱 GUI 앱 (Windows / macOS / Linux, `egui` 기반)
  - `solidcraft-web`: 브라우저 WASM/WebGPU 실행 버전 (`solidcraft.io/app`)
  - `solidcraft-cli`: 헤드리스 자동화 및 MCP 서버 실행기 (`uvx solidcraft mcp` / `solidcraft-cli mcp`)
  - `solidcraft-quicklook`, `ui-kit-gallery`

### 1.2 핵심 크레이트 아키텍처 (`crates/`)
PlanBOM과 동일한 **순수 Rust + `egui` + WASM 듀얼 타깃** 구조에서, 기능과 자동화 계층을 아래와 같이 명확히 분리하고 있다.

| 영역 | 주요 크레이트 | 기획/아키텍처 인사이트 |
| :--- | :--- | :--- |
| **AI / MCP 계층** | `mcp-server`, `mcp` | JSON-RPC 2.0(stdio 및 Streamable HTTP `/mcp`) 지원. `tools.rs`, `resources.rs`, `prompts.rs`, `batch_report.rs`, `step_delta.rs`, `step_log.rs`, `mesh_warnings.rs`로 변경 내역 델타와 검증 경고를 구조화해 AI에게 반환 |
| **명령/스크립팅 계층** | `script`, `control`, `control-egui`, `ui-intent`, `ui-registry` | 툴바·팔레트·스크립트·MCP·인앱 채팅이 **동일한 엔진 명령(`run(command, args)`)**을 실행하며 절대 모달 다이얼로그를 띄우지 않음 |
| **피처/파라메트릭 계층** | `doc`, `sketch`, `profile`, `feature-sheet-metal`, `feature-drawing`, `feature-route`, `feature-holes`, `feature-frames`, `feature-weld` | 히스토리 타임라인과 단위 인식(unit-aware) 파라미터 테이블 기반. 치수 하나만 바꿔도 전체 모델이 재빌드됨 |
| **뷰포트/렌더 계층** | `viewport`, `viewport-egui`, `viewport-gpu`, `render`, `look` | 비동기 렌더 잡(`render.preflight`, `render.start`, `render.status`, `render.cancel`, `render.export`)으로 AI가 설계 결과를 시각적으로 확인 가능 |
| **플러그인/생태계 계층** | `craft-plugin`, `craft-plugin-wasm`, `exchange`, `io` | WASM 샌드박스 플러그인으로 외부 명령·임포터·테마 확장. STEP/IGES/3MF/STL/OBJ/glTF/OpenUSD 입출력 및 평면 전개 DXF 내보내기 |

### 1.3 내장 MCP 서버의 3+1 운영 모드 (`docs/mcp.md`)
SolidCraft는 외부 AI 코딩 에이전트(Claude Code, Codex, Cursor, VS Code, Zed 등)가 CAD를 직접 조종하도록 **표준 MCP 서버**를 내장했다.

1. **Auto 모드 (`solidcraft-cli mcp`)**: 실행 중인 데스크톱 앱(`--control`)이 있으면 자동으로 브리지 연결하고, 없으면 헤드리스 세션으로 시작.
2. **Bridged 모드 (`--connect 127.0.0.1:7878`)**: 실행 중인 GUI 창에 실시간으로 붙어 사용자가 AI가 모델링하는 과정을 눈으로 확인하고, 창 스크린샷·선택 컨텍스트를 AI와 공유.
3. **Headless 모드 (`--headless`)**: GUI 없이 인프로세스로 고속 실행(CI, 배치 생성, 자동 검증용).
4. **Streamable HTTP 모드 (`--http 127.0.0.1:8765`)**: 대용량 어셈블리를 메모리에 올려둔 **단일 웜(warm) 세션**에 여러 AI 클라이언트가 동시 접속.
   - **보안 모델**: 루프백 바인딩 강제(`127.0.0.1` / `[::1]`), OS 엔트로피 기반 32바이트 Bearer 토큰 검증, `Host`/`Origin` DNS 리바인딩 차단.

### 1.4 인앱 에이전트 패널 및 생태계
- **인앱 Agent Chat**: 뷰포트 선택 항목을 컨텍스트 알약(pill)으로 첨부, 메시지 단위 Undo, **Ask / Edits / All** 권한 승인 단계 제공.
- **생태계 확장**:
  - `TomasDJo/solidcraft-woodwork` (Stars 102): 파라메트릭 캐비닛·서랍·결합부 생성과 동시에 **자재 목록 및 재단표(cut list)** 산출.
  - `randomonkey05/SolidCraft-Agent-Skills` (Stars 28): Claude가 SolidCraft의 베타 제약사항을 우회해 정확히 모델링할 수 있도록 도메인 스킬·가이드 제공.

---

## 2. 호두AI CAD (`AI 호두캐드` / '호두의 AI 분석실') 심층 분석

### 2.1 기획 의도 및 포지셔닝
유튜브 채널 **[호두의 AI 분석실]**(운영자 '호두감자')에서 기획·시연한 대화형 웹 CAD 프로젝트로, 기존 CAD의 높은 진입장벽을 낮추어 **"말로 그리는 CAD (Text-to-CAD)"** 경험을 제공한다.

### 2.2 핵심 워크플로 및 UX 차별화 포인트
1. **대화형 생성 및 부분 수정 (AI 제도봇 '캐디')**:
   - 자연어 채팅/음성 입력("40평 집에 방 3개, 욕실 2개로 그려줘", "정삼각형 그려줘") → AI가 설계 계획을 수립하고 도면에 직접 작도·검수.
   - 기존 도면의 부분 수정("이 방 두 개 합쳐줘", "치수 이렇게 바꿔줘")을 대화로 반복 수행.
2. **명령줄 동시 출력(Command-Line Echo) & 투명한 신뢰 구축**:
   - AI가 도면을 그릴 때 **실제 CAD 명령어 시퀀스가 하단 명령줄에 동일하게 찍혀** 사용자가 작업 과정을 투명하게 이해하고 검증할 수 있음.
   - 초보자는 CAD 명령어를 자연스럽게 학습하고, 숙련자는 결과를 즉시 신뢰하거나 잘못된 명령만 Undo/Redo 가능.
3. **수동 · AI 하이브리드 조작**:
   - AI가 초안을 작성한 뒤 사용자가 기존 CAD 단축키와 마우스 선택 도구로 정밀 편집을 끊김 없이 이어받는 흐름.
4. **지원 도메인 및 포맷 실무 호환성**:
   - 건축 평면도, 기어박스 하우징 3면도, 단선결선도, 배관 계통도, 공장 설비 배치도, 손그림 사진의 CAD 도면화.
   - **DWG / DXF / PDF / STEP** 표준 포맷 입출력과 2D→3D 변환, 개략 물량/적산 확인 보조.
5. **외부 AI 구독 연동 모델**:
   - 별도 고가 자체 모델 대신 사용자가 보유한 **Claude, ChatGPT(GPT/Codex), Gemini** 등 기존 AI 구독 계정이나 API를 연결하는 BYO-AI(Bring Your Own AI) 구조.

---

## 3. PlanBOM 현재 코드베이스 대조 및 3자 비교 매트릭스

`src/` 기준 현재 구현된 역량을 두 벤치마크 대상과 비교한다.

| 비교 항목 | SolidCraft | 호두AI CAD | PlanBOM 현재 (`src/`) |
| :--- | :--- | :--- | :--- |
| **주 도메인** | 기계/제품 파라메트릭 3D CAD | 범용 건축·기계·설비 Text-to-CAD | **건축·MEP(덕트/배관/장비) 엔지니어링 & BOM/적산** |
| **기술 스택** | 순수 Rust + `egui` + WASM/WebGPU | 웹(Chrome) 기반 + 외부 AI 연동 | **순수 Rust + `egui` + 오프라인 단일 HTML(`PlanBOM.html`)** |
| **대용량 3D / BIM** | B-Rep 기반 기계 어셈블리 | 경량 2D/3D 변환 | **5억 삼각형 대용량 NWD 파서·뷰어 (`nwd/`, `nwview.rs`, `nwqty.rs`)** |
| **엔지니어링 검토** | 간섭 검사, 조인트 모션 | 개략 물량·적산 보조 | **간섭(`clash.rs`), 등마찰 풍량/풍속(`airflow.rs`), 도면 체크(`drawcheck.rs`)** |
| **물량 산출(BOM)** | 어셈블리 BOM, 플러그인 재단표 | 개략 물량 확인 | **실측 수량 100% 보장 BOM (`aibom.rs`, `cadqty.rs`, `schedule.rs`)** |
| **도면 입출력** | STEP, IGES, 3MF, STL, DXF 전개 | DWG, DXF, PDF, STEP | **DXF/CAD 파싱(`cad/`), DXF 출력(`dxfout.rs`), NWD, 래스터(`raster.rs`)** |
| **명령줄 / DSL** | 전 기능 명령화 (`script`, `control`) | **하단 명령줄 동시 출력(Echo)** | 미구현 (GUI 리본/패널 버튼 중심: `ribbon.rs`, `panels.rs`) |
| **AI 연동 방식** | **내장 MCP 서버** + 인앱 Agent Chat | 대화형 제도봇('캐디') + BYO-AI | **로컬 3종 CLI(`claude`·`codex`·`agy`) 병렬 엔진 (`aicli.rs`, `aiauto.rs`, `aibom.rs`)** — 현재는 **읽기 전용 검토/초안** |
| **시각 피드백 루프** | 비동기 렌더 잡 + 창 스크린샷 MCP | 실시간 캔버스 작도 표시 | 미구현 (`raster.rs`는 있으나 AI 에이전트 호출 도구로 미노출) |
| **파라메트릭 부품** | 히스토리 타임라인 + 스케치 구속조건 + 판금 전개 | 대화형 치수 변경 | 정적/반파라메트릭 부품 정의 (`parts.rs`, `array.rs`) |

---

## 4. PlanBOM의 독보적 강점 및 흡수할 핵심 기획 레퍼런스

### 4.1 PlanBOM이 유지·강화할 독보적 차별점
1. **MEP/건축 엔지니어링 정밀도**: `airflow.rs`(등마찰 풍속/압력손실), `clash.rs`(간섭 좌표·치수), `drawcheck.rs`(도면 오류 검토)는 범용 Text-to-CAD가 갖지 못한 강력한 실무 무기다.
2. **실측 수량 100% 보장 BOM**: `aibom.rs`의 `draft_from_ai()`처럼 AI가 단가·부자재·공종을 보완하되 **물량(qty)은 도면 실측값으로 강제 고정**하는 신뢰성 아키텍처.
3. **초대용량 NWD & 오프라인 단일 HTML 웹판**: `nwd/` 엔진과 `web/PlanBOM.html`(5.5MB)은 별도 서버·설치 없이 현장에서 즉시 열리는 독보적 배포 모델.
4. **3종 로컬 CLI(`claude`·`codex`·`agy`) 병렬 합의 엔진**: 이미 `aicli.rs`·`aiauto.rs`로 구축 완료된 BYO-AI 인프라(API 키 불필요, 비동기 `mpsc`, `CREATE_NO_WINDOW`).

### 4.2 흡수할 핵심 기획 레퍼런스 Top 6

| 출처 | 흡수할 기획 요소 | PlanBOM MEP/건축 도메인 재해석 |
| :--- | :--- | :--- |
| **호두AI** | **명령줄 동시 출력(Command-Line Echo)** | 하단 도킹 명령 바(Command Bar) + 모든 리본/AI 작도를 **`PlanScript` 명령어**로 기록·실행·Undo |
| **호두AI** | **대화형 Text-to-CAD & 하이브리드 편집** | 자연어 지시 → 3종 CLI가 `PlanScript` 시퀀스 생성 → **고스트 프리뷰(Diff)** 확인 후 반영, 이후 마우스/단축키 수동 편집 |
| **SolidCraft** | **단일 명령 엔진 (`run(command, args)`)** | UI 리본, 명령줄, 스크립트, 인앱 AI 채팅, MCP 서버가 모두 **동일한 트랜잭션 명령 실행기**를 공유 (다이얼로그 블로킹 금지) |
| **SolidCraft** | **내장 MCP 서버 (Auto/Bridged/Headless)** | `bom_like_plan mcp` 모드로 외부 `claude`·`codex`·`agy`가 모델 조회, `PlanScript` 실행, `clash`/`airflow` 검증 수행 |
| **SolidCraft** | **시각 피드백 루프 (뷰포트 캡처)** | 기존 `raster.rs`를 활용해 **2D/3D 뷰포트 PNG 스냅샷 MCP 도구** 노출 → AI가 배관/덕트 배치를 눈으로 확인하고 자가 교정 |
| **SolidCraft** | **파라메트릭 & 판금(Sheet Metal) 산출** | `parts.rs` 치수 파라미터화 + 덕트/피팅 **판금 전개 면적·두께별 철판 중량·플랜지/보강재** 정밀 BOM 산출 |
