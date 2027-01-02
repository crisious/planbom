# PlanBOM 멀티 AI CLI(Claude · Codex · Antigravity) 연동 및 역할 분담·교차 검증 작업 자동화

- **날짜**: 2026-12-26
- **상태**: 배포 완료 (`8b5dd8d`)
- **대상**: `planbom`

## 1. 목표 및 방향
로컬 PC에 설치된 `claude`, `codex`, `agy`(Antigravity) 3종 CLI를 PlanBOM 데스크톱 앱에 연결하고, **설계·간섭(Clash)·풍량/풍속(Airflow)·도면 검사·BOM 초안 검토**에 3종 에이전트가 역할을 분담하고 교차 검증하여 참여하는 기능을 구현한다.

## 2. 실측 CLI 실행 사양 (Windows)

| CLI | 버전(실측) | 비대화형·읽기 전용 실행 플래그 | 프롬프트 전달 |
| :--- | :--- | :--- | :--- |
| `claude` | `2.1.358 (Claude Code)` | `-p --tools "" --no-session-persistence` | UTF-8 `stdin` 파이프 |
| `codex` | `codex-cli 0.180.0` | `exec --skip-git-repo-check -s read-only -` | UTF-8 `stdin` 파이프 |
| `agy` | `1.6.4` | `--disable-slash-commands --print-timeout 120s -p <prompt>` | `-p` 인자 (16KB 안전 절단) |

- Windows GUI 앱 실행 시 콘솔 창 팝업 방지를 위해 모든 `std::process::Command`에 `CREATE_NO_WINDOW (0x0800_0000)` 적용.
- 모든 실행은 `std::thread` + `std::sync::mpsc` + `ctx.request_repaint()`로 비동기 수행하여 `egui` UI 프레임을 블로킹하지 않음.
- `wasm32` 타깃에서는 조건부 컴파일로 안전한 스텁을 제공하여 경고/에러 없이 빌드됨.

## 3. 역할 분담 및 교차 검증 아키텍처
1. **Claude CLI** (`설계·물량 초안 / 계통 분석`): 모델 물량·부자재 누락 공종 도출, 설비 계통 및 시공성 관점 초안 작성.
2. **Codex CLI** (`수치·규격·간섭 정밀 검증`): 수량·단가·등마찰 풍속/압력손실·간섭 좌표/치수 수치 검증 및 해결책 도출.
3. **Antigravity CLI** (`교차 검증 · 통합 합의안 도출`): 앞선 분석과 도면 지표를 교차 대조해 상충 항목을 조정하고 최종 합의 액션 플랜 생성.

- 활성화된 CLI만 병렬 실행(1~2종만 연결되어도 가용 에이전트로 정상 동작 및 폴백).
- `merge_consensus()`가 성공/실패 결과를 통합 합의 리포트로 병합.

## 4. 주요 변경 파일
- `src/aicli.rs` (신규): 3종 CLI 자동 탐색, 수동 경로 설정, 버전 프로브, 읽기 전용 비동기 실행, JSON 블록 추출, 단위 테스트.
- `src/aiauto.rs` (신규): `ModelSnapshot` 추출, 역할별 프롬프트 빌더, 병렬 실행 엔진, `AI 작업 자동화` 창, 원클릭 후속 조치 연동(BOM/간섭/풍량 창 열기, Markdown 복사/저장), 단위 테스트.
- `src/start.rs`: `Settings`에 `ai_mode: AiMode`, `cli: [CliConfig; 3]` 추가 및 직렬화.
- `src/app.rs`: `App`에 `aicli`, `aiauto` 상태 필드 추가 및 초기화.
- `src/options.rs`: `멀티 AI CLI 연동` 섹션 추가(모드 선택, 활성화 체크박스, 수동 경로 입력, 감지/버전 상태, 개별/일괄 확인 버튼, 자동화 창 열기).
- `src/ribbon.rs`: `Cmd::AiAuto` 리본 명령 및 `Addins` 탭 버튼 추가.
- `src/panels.rs`: `self.aiauto_window(ctx)` 호출 추가.
- `src/aibom.rs`: `local_cli_ready()`, `ai_ready()` 확장, `aibom_ai_local_cli()`, `cli_bom_prompt()`, `build_cli_bom_draft()` 추가(API 키 없이 멀티 CLI로 BOM 초안 생성, `draft_from_ai()`로 도면 실측 수량 강제 보존, 참여 CLI 노트 기록) 및 단위 테스트 `cli_bom_draft_preserves_measured_qty` 추가.
- `src/main.rs`: `mod aicli; mod aiauto;` 선언 추가.

## 5. UI 진입 경로
1. 리본 `애드인(Add-ins)` 탭 → **`AI 자동화`**
2. `관리(Manage)` 탭 → **`환경 설정`** → `멀티 AI CLI 연동` → **`AI 작업 자동화 열기`**
3. 리본 `애드인(Add-ins)` 탭 → **`BOM 초안`** → **`AI로 초안 작성`** (로컬 CLI 모드 시 API 키 불필요)

## 6. 검증 결과 (2026-12-26)
- `cargo test --manifest-path Cargo.toml`: **113 passed; 0 failed; 18 ignored** (경고 0건)
- `cargo check --manifest-path Cargo.toml --target wasm32-unknown-unknown`: **성공** (경고 0건)
- `cargo build --manifest-path Cargo.toml --release`: **성공** (경고 0건)
- `web/build-web.ps1`: **성공** (`web/PlanBOM.html` 5.5 MB / 5,784,742 bytes, 템플릿 치환 누락 없음)
- Git 커밋·푸시: `main` → `origin/main` (`8b5dd8d`, 10 files changed, 1456 insertions(+), 4 deletions(-))
- 로컬 CLI 프로브: `claude 2.1.358`, `codex 0.180.0`, `agy 1.6.4` 모두 비대화형 `OK (EXIT=0)`
