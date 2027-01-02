# PlanBOM Wave 2 차기 개발 계획서

> **작성일**: 2026-12-27  
> **문서 상태**: 배포 완료 (`cb05570`)  
> **기반 성과**: NWD 호환성 Phase 1~3(`d93055a`), 3종 CLI 연동(`8b5dd8d`), AI CAD Phase 1~5(`5795bd1`)  
> **목표**: 라이브 GUI 연동 MCP, 양방향 `PlanScript` 및 다공종 지능형 라우팅, 순수 Rust STEP 3D 내보내기, NWD Phase 4 고도화

---

## 배경 및 범위

Wave 1(`5795bd1`)에서 `PlanScript` DSL, Text-to-MEP 코파일럿(고스트 프리뷰·3종 CLI 자율 설계), 헤드리스 MCP 서버(`--mcp`), 판금 BOM 및 직교 자동 라우팅(`autoroute.rs`)의 기반이 완성되었습니다.  
Wave 2는 이를 **실시간 라이브 GUI 연동**, **완전한 양방향 스크립트/수동 Echo**, **다공종 장애물 회피 및 `AUTOSIZE`**, **외부 3D CAD 교환(STEP)**, **NWD Phase 4 보강**으로 확장합니다.

---

## Track 1 — 라이브 GUI 브리지 MCP 서버 & 뷰포트 선택 요소 컨텍스트 *(Stage 1)*

### 아키텍처
- **데스크톱 루프백 JSON-RPC 브리지 (`#[cfg(not(target_arch = "wasm32"))]`)**
  - GUI 실행 시 `127.0.0.1:0` 동적 빈 포트 TCP 리스너를 백그라운드 스레드에 기동.
  - 포트/PID 상태 파일을 사용자 임시 디렉터리(`std::env::temp_dir().join("planbom-mcp-bridge.json")`)에 기록.
  - 수신한 JSON-RPC 요청을 `mpsc` 채널로 메인 `App` 루프에 전달하고 `egui::Context::request_repaint()`로 즉시 깨워 처리 후 응답 채널로 반환.
  - 환경 설정(`options.rs`)에서 라이브 MCP 브리지 활성화 여부를 확인/복사 가능.
- **Auto Bridged / Headless MCP (`bom_like_plan.exe --mcp`)**
  - 프로젝트 파일 인자가 없고 `--mcp-standalone` 플래그가 없으며 상태 파일의 라이브 GUI 브리지가 응답하면 **투명 프록시(Bridged Mode)**로 동작.
  - 라이브 GUI가 없거나 `--mcp-standalone` 지정 시 기존 헤드리스 인메모리 `McpServer`로 동작.
- **선택 도구 및 코파일럿 Selection Pills**
  - MCP 도구: `get_selection`, `select_elements` 추가.
  - `aicopilot.rs`: 현재 2D/3D 뷰포트 선택 요소가 있을 때 상단에 선택 요약 배지(Pill)와 컨텍스트 포함 토글 표시, 프롬프트 빌더에 선택 요소 ID·좌표·규격을 최우선 주입.

### 대상 파일
- `src/mcp.rs`
- `src/main.rs`
- `src/app.rs`
- `src/aicopilot.rs`
- `src/options.rs`

### 수용 기준 및 체크리스트
- [x] 데스크톱 GUI 루프백 브리지 상태 파일 및 JSON-RPC 핸들러 구현
- [x] `--mcp` Auto Bridged/Headless 자동 전환 및 `--mcp-standalone` 플래그 지원
- [x] MCP 도구 `get_selection`, `select_elements`, `export_planscript` 추가
- [x] `AI 제도 코파일럿` 내 선택 요소 Pill 배지 및 선택 컨텍스트 프롬프트 주입
- [x] 단위 테스트: 브리지/선택 도구 JSON-RPC 검증

---

## Track 2 — 양방향 `PlanScript` 직렬화·수동 작도 Echo·다공종 라우팅 & `AUTOSIZE` *(Stage 1)*

### 아키텍처
- **모델 → `PlanScript` 역변환기 (`export_planscript`)**
  - `export_planscript(proj: &Project, level: Option<usize>) -> String`을 `planscript.rs`에 구현.
  - 하단 명령줄(`EXPORT`), `AI 제도 코파일럿`의 `'현재 도면 스크립트 불러오기'` 버튼, MCP `export_planscript` 도구에서 공통 호출.
- **수동 작도 명령줄 Echo**
  - `plan.rs` / `app.rs` / `array.rs`에서 벽·덕트·배관·트레이·장비·터미널·기둥·문/창 배치 및 이동/배열 시 대응 `PlanScript` 한 줄을 하단 콘솔에 Echo.
- **다공종 자동 라우팅 & 외부 장애물 AABB 회피 & `AUTOSIZE`**
  - `autoroute.rs`: `route_orthogonal_with_obstacles`를 통해 기둥 + 외부 장애물 AABB(링크 NWD 등) 회피 지원.
  - `AUTOROUTE [DUCT|PIPE|TRAY]` 명령 지원.
  - `AUTOSIZE` 명령: `airflow::compute`의 등마찰법 추천 덕트 규격(`suggested`)을 덕트에 자동 반영하고 변경 건수를 보고.

### 대상 파일
- `src/planscript.rs`
- `src/autoroute.rs`
- `src/aicopilot.rs`
- `src/plan.rs`
- `src/app.rs`

### 수용 기준 및 체크리스트
- [x] `export_planscript(proj, level)` 구현 및 왕복(Round-Trip) 단위 테스트 통과
- [x] `EXPORT`, `AUTOSIZE`, `AUTOROUTE DUCT|PIPE|TRAY` 명령 구현
- [x] 외부 장애물 AABB 회피 라우팅 단위 테스트 통과
- [x] `AI 제도 코파일럿` `'현재 도면 스크립트 불러오기'` 버튼 연동
- [x] 수동 작도 주요 요소 배치/이동 Echo 연동 (`src/plan.rs`, `src/array.rs`, `src/planscript.rs`)

---

## Track 3 — 순수 Rust ISO 10303-21 STEP(`.step`) 3D CAD 내보내기 *(Stage 2)*

### 아키텍처
- 데스크톱·WASM 공통 순수 Rust `src/stepout.rs` 모듈 구현.
- AP203/AP214 `FACETED_BREP` / `CLOSED_SHELL` 기반으로 `parts.rs` 3D 부품 및 전체 3D 설비 모델을 `.step`으로 내보내기.
- MCP `export_step` 도구 연동.

### 체크리스트
- [x] `src/stepout.rs` 순수 Rust STEP 익스포터 구현
- [x] `parts.rs` 및 리본/메뉴 `.step` 내보내기 연동
- [x] MCP `export_step` 도구 추가 및 검증 테스트

---

## Track 4 — NWD Phase 4 고도화 & 4개 국어 README 동기화 *(Stage 2)*

### 아키텍처
- 플랜트 E3D/IFC 속성 추출 및 비삼각형 선형 부재 처리 보강.
- `README.md`, `README.en.md` 등 다국어 문서에 Wave 2 기능 반영.

### 체크리스트
- [x] NWD 플랜트 E3D/IFC 속성 및 비삼각형 선형 부재 처리 보강
- [x] 다국어 README 동기화 및 최종 5대 품질 게이트 통과 (`134 passed, 0 failed, 18 ignored`, Fast Gate 12/12, release build, wasm32 check, 경고 0건)
