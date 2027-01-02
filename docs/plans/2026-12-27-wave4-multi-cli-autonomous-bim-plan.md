# Wave 4 개발 계획서 — Claude · Codex · Antigravity CLI 연동 BIM 자동 설계 및 검증

- **작성일**: 2026-12-27
- **기준 커밋**: `planbom` `main` HEAD (`d9fafe5`)
- **상태**: 배포 완료 (`693d508`)
- **대상 범위**: `src/aicli.rs`, `src/mcp.rs`, `src/autobim.rs`(신규), `src/bimcheck.rs`(신규), `src/planscript.rs`, `src/aiauto.rs`, `src/main.rs`, `src/app.rs`, `src/options.rs`
- **UI 폰트 안전 규칙**: `NanumGothic` 글리프 안전 문자(한글, ASCII 영숫자, 기본 ASCII 기호 `-`, `/`, `:`, `()`, `[]`, `%`, `+`, `~`, `=`, `,`, `.`) 위주로 UI 문구 작성. 특수 유니코드 화살표·이모지·박스 기호는 UI 문자열에 사용하지 않음.

---

## 1. As-Is vs To-Be 아키텍처 진단

### 1.1 현재(`d9fafe5`) 구조의 한계 (As-Is)

`src/aicli.rs`와 `src/aiauto.rs`는 Wave 1~3을 거치며 3종 로컬 CLI(`claude`, `codex`, `agy`)를 병렬 실행하고 합의 리포트를 생성하는 기반을 마련했으나, **자율 BIM 설계·검증 폐루프**로 확장하기에는 다음 5가지 구조적 한계가 존재합니다.

1. **단발성 텍스트 프롬프트 방식**: `cli_exec_args()`가 `claude --tools ""` / `codex exec -s read-only -` / `agy -p ...`로 실행되며, 에이전트가 PlanBOM MCP 서버 도구를 직접 호출하거나 모델 상태를 능동적으로 질의·수정할 수 없음.
2. **뷰포트 PNG 멀티모달 입력 부재**: `mcp.rs`에 `render_viewport_png`가 이미 구현되어 있으나, `aicli.rs` 실행 파이프라인이 PNG 이미지를 CLI에 첨부(`codex -i`, `agy --add-dir` 등)하지 못해 시각 감사(Visual Audit)가 불가능.
3. **JSON Schema 구조화 출력 강제 부재**: 자유 텍스트 응답에서 `extract_json_block()` 휴리스틱에 의존하므로 파싱 실패 및 스키마 불일치 위험이 상존.
4. **`agy` 16KB `-p` 프롬프트 절단 문제**: Windows 명령줄 길이 제한을 피하기 위해 `aicli.rs`가 `prompt.len() < 16_000`으로 단순 바이트 슬라이스(`&prompt[..16_000]`) 처리함(멀티바이트 UTF-8 문자 경계 패닉 위험 및 컨텍스트 손실).
5. **프로세스 트리 강제 종료 및 취소 안전성 미흡**: 타임아웃 시 `child.kill()`만 호출하여 손자 프로세스(서브 셸, MCP 자식 프로세스)가 잔류할 수 있음.

### 1.2 Wave 1~3 재사용 자산

| 모듈 | 재사용 핵심 기능 | Wave 4 연결 지점 |
| :--- | :--- | :--- |
| `src/mcp.rs` | JSON-RPC 2.0 stdio 서버, `run_planscript`, `render_viewport_png`, `run_engineering_checks`, `get_korean_estimate`, `export_ifc4`, `export_c3r_xml`, `export_bcf_zip`, `run_hydronics_check`, `run_tray_check`, `auto_resolve_crossings`, `detect_bwo_openings` | 격리 샌드박스 모드(`--mcp-sandbox`) 확장 |
| `src/planscript.rs` | 양방향 DSL, 드라이런 `ScriptPreview`, 단일 Undo 트랜잭션, `StepDelta` | 고수준 매크로 4종 추가 |
| `src/autoroute.rs` | 다공종 자동 라우팅 | `AUTO_MEP_SYSTEM` 내부 엔진 |
| `src/mepeng.rs` | Hazen-Williams 수배관 계산, 케이블 트레이 충전율/전압강하, Auto-Crossing, BWO 관통 슬리브 | Gate 5, Gate 6, `AUTO_SLEEVES` |
| `src/kestimate.rs` | 한국형 3분할 적산, C3R XML 출력 | Gate 7 예산 편차 검증, 납품 패키지 |
| `src/openbim.rs` | 순수 Rust IFC4 Export/Import, BCF 2.1 ZIP | Gate 7 IFC4 왕복 무결성, 납품 패키지 |
| `src/clash.rs` / `src/airflow.rs` / `src/drawcheck.rs` | 3D 간섭, 덕트 풍량/유속, 도면 개구부·미연결 단부 검증 | Gate 1~4 결정적 평가 |
| `src/underlay.rs` / `src/convert.rs` / `src/revdiff.rs` | DWG/DXF 언더레이 3D 변환, 래스터 심볼 인식, 리비전 비교 | Phase 2 다중 입력 변환기 |

### 1.3 To-Be 폐루프 BIM 자율 설계·검증 아키텍처

```mermaid
flowchart LR
    IN["다중 입력\n(Brief JSON / DXF / PNG / IFC4)"] --> AB["autobim.rs\nPlanScript 매크로 생성"]
    AB --> SBX["격리 샌드박스 MCP\n(--mcp-sandbox)"]
    SBX --> CL["Claude CLI\n초안 설계/조닝"]
    CL --> PS["planscript.rs\n드라이런 + 단일 Undo"]
    PS --> BC["bimcheck.rs\n7대 게이트 + 0~100 점수"]
    BC -->|Defect JSON| CX["Codex CLI\n표적 수정(Repair)"]
    CX --> PS
    BC -->|Pass 또는 상한 도달| VW["render_viewport_png\n다중 각도 PNG 렌더"]
    VW --> AG["Antigravity CLI\n시각 감사 + 최종 판정"]
    AG -->|re-repair| CX
    AG -->|Approve| PKG["표준 BIM 납품 패키지\n(.planbom/.ifc/.step/.bcfzip/.c3r.xml/.csv/views/*.png)"]
```

---

## 2. Phase 1 — 에이전틱 CLI 런타임 및 격리 샌드박스 MCP 브리지

- **대상 파일**: `src/aicli.rs`, `src/mcp.rs`

### 2.1 `--mcp-sandbox` 격리 모드

- `main.rs`에 `--mcp-sandbox <session-dir>` 플래그를 추가하여 메인 GUI 프로젝트와 분리된 임시 작업 디렉터리 내의 샌드박스 프로젝트 파일(`sandbox.planbom`)에서만 읽고 쓰도록 격리.
- **권한 등급 분리**:
  - `ReadOnly` (감사·검증용): `get_model_summary`, `list_elements`, `get_selection`, `run_engineering_checks`, `get_bom_schedule`, `get_korean_estimate`, `run_hydronics_check`, `run_tray_check`, `detect_bwo_openings`, `render_viewport_png`.
  - `Propose` (설계·수정 제안용): `ReadOnly` + `run_planscript`(드라이런 강제), `export_planscript`.
  - `Apply` (샌드박스 내부 커밋): `Propose` + `run_planscript`(apply), `undo`, `redo`, `auto_resolve_crossings`, `export_ifc4`, `export_c3r_xml`, `export_bcf_zip`, `export_step`.
  - **차단**: 임의 파일 경로 `load_project`/`save_project`/`export_dxf`는 샌드박스 루트 바깥 경로 접근을 정규화 후 거부(`-32001 Path outside sandbox`).

### 2.2 로컬 설치 3종 CLI 실제 지원 플래그 매트릭스

로컬 환경에서 직접 확인한 버전 및 `--help` 출력 기준입니다.

| 항목 | Claude Code (`2.1.358`) | Codex CLI (`0.180.0`) | Antigravity CLI (`1.6.4`) |
| :--- | :--- | :--- | :--- |
| 비대화형 실행 | `-p` / `--print` | `exec` (프롬프트 stdin `-`) | `-p` / `--print` |
| 출력 형식 | `--output-format stream-json` / `json` / `text` | `--json` (JSONL), `-o` / `--output-last-message <FILE>` | `--output-format stream-json` / `json` / `text` |
| 입력 형식 | `--input-format stream-json` / `text` | stdin (`-`) | `--input-format stream-json` / `text` |
| JSON Schema 강제 | `--json-schema <schema>` (`--print` 전용) | `--output-schema <FILE>` | `--json-schema <string\|path>` |
| 도구/권한 격리 | `--tools ""`, `--allowedTools <tools...>`, `--permission-mode <mode>`, `--restricted` | `-s read-only` (또는 `workspace-write`), `--ignore-user-config`, `--ignore-rules` | `--sandbox`, `--mode plan\|accept-edits\|auto`, `--disable-slash-commands` |
| MCP 주입 | `--mcp-config <configs...>`, `--strict-mcp-config` | `-c mcp_servers...` (레거시 override, 주의: deprecated 표기) | `--settings <json\|path>` (세션 한정, 미저장) / `agy mcp add` |
| 이미지/디렉터리 전달 | `--add-dir <dirs...>` | `-i` / `--image <FILE>...`, `-C` / `--cd <DIR>` | `--add-dir <dir>` (반복 가능) |
| 세션 비영속성 | `--no-session-persistence` (`--print` 전용) | `--ephemeral`, `--skip-git-repo-check` | `--new-project` / 임시 워크스페이스 |
| 타임아웃/폴백 | `--fallback-model <model>` | 외부 타임아웃 제어 | `--print-timeout <dur>` (기본 `0s`) |

> **주의**: `codex exec`의 `-c/--config`는 현재 `0.180.0` 도움말에서 Deprecated로 표기되어 있으며, `agy`의 `mcp_config`는 전역 설정 대신 `--settings` 인라인 JSON/파일 경로로 세션 한정 주입하는 전략을 우선 검증한다.

### 2.3 PNG 뷰포트 전달 및 `agy` 16KB 잘림 회피 전략

- **`agy` 임시 스냅샷 워크스페이스**: `prompt`를 `-p` 인자로 직접 16KB 슬라이싱하는 기존 방식을 제거하고, 세션별 임시 디렉터리(`<temp>/planbom-agy-<uuid>/`)에 다음 파일을 UTF-8로 기록한다.
  - `prompt.md`: 전체 역할 지시, 스냅샷, Defect JSON
  - `model_summary.json`: 모델 요약
  - `views/plan.png`, `views/iso.png`, `views/clash.png`: 오프스크린 렌더 PNG
  - 실행 인자: `agy --add-dir <temp_dir> --disable-slash-commands --sandbox --output-format stream-json --json-schema <schema_path> --print-timeout 180s -p "Read prompt.md and images in views/, then return JSON matching the schema."`
- **`codex exec`**: `-i views/plan.png -i views/iso.png --output-schema <schema_path> --json -o <last_msg.json> --ephemeral --skip-git-repo-check -s read-only -` (stdin으로 전체 프롬프트 전달).
- **`claude`**: `--print --tools "" --strict-mcp-config --mcp-config <sandbox_mcp.json> --no-session-persistence --output-format stream-json --json-schema <schema_str> --system-prompt <role_prompt>` (stdin으로 전체 프롬프트 전달).

### 2.4 실시간 이벤트 파싱 및 프로세스 트리 강제 종료

- `stream-json` / `--json` JSONL 스트림을 줄 단위로 파싱하여 UI에 진행 이벤트(`CliEvent::Status`, `CliEvent::ToolCall`, `CliEvent::PartialText`, `CliEvent::Completed`, `CliEvent::Failed`)를 전송.
- **프로세스 트리 종료(Windows)**: `CREATE_NEW_PROCESS_GROUP` 플래그로 스폰하고, 취소/타임아웃 시 `taskkill /PID <pid> /T /F` (장기적으로 Job Object 래퍼 검토)를 호출하여 MCP 자식 프로세스까지 확실히 정리.
- **재시도·폴백**: 일시적 오류(exit != 0, 네트워크/레이트리밋, JSON Schema 검증 실패) 시 지수 백오프 1회 재시도 후 `fallback-model` 또는 다음 가용 CLI로 승격.

---

## 3. Phase 2 — 다중 입력 BIM 자동 생성 프리미티브

- **대상 파일**: `src/autobim.rs`(신규), `src/planscript.rs`

### 3.1 다중 입력 경로 통합 (`InputSource`)

1. **자연어/구조화 프로그램 브리프**: JSON(`brief.json`: 건물 규모, 층고, 실 목록, 공종 요구사항, 예산 상한) 또는 자유 텍스트.
2. **DWG/DXF 언더레이 3D 변환**: `src/underlay.rs` 및 `src/convert.rs` 결과를 초기 벽/실/개구부 PlanScript로 직렬화.
3. **PNG 심볼 인식**: `src/revdiff.rs`의 래스터 심볼 검출 결과를 장비/단말기 배치 후보(`TERMINAL`, `SPRINKLER`, `LIGHT`)로 변환.
4. **기존 IFC4 / 연결 NWD 코디네이션**: `src/openbim.rs` 및 `src/nwlink.rs` 참조 모델을 기준 지오메트리로 적재.

### 3.2 고수준 결정적 PlanScript 매크로 4종

모든 매크로는 `planscript.rs`의 기존 드라이런(`ScriptPreview`) 및 단일 Undo 트랜잭션 계약을 준수합니다.

| 매크로 | 문법 예시 | 결정적 동작 | 에러 계약 |
| :--- | :--- | :--- | :--- |
| `ZONE_FLOOR` | `ZONE_FLOOR level="1F" w=24000 d=16000 grid=6000 corridor=2000` | 외벽, 그리드 기둥, 중앙 복도 및 실(`ROOM`) 분할, 기본 출입문 배치 | `w<=0`, `d<=0`, `grid<2000` 시 실패 |
| `AUTO_TERMINALS` | `AUTO_TERMINALS sys=sa spacing=4000 flow=450 z=2700` | 각 `ROOM` 내부에 등간격 디퓨저/스프링클러/조명 배치 | 대상 `ROOM` 0개 시 경고 및 0건 반환 |
| `AUTO_MEP_SYSTEM` | `AUTO_MEP_SYSTEM kind=duct\|pipe\|tray main_z=2800` | 장비와 단말기를 연결하는 간선/지관 자동 라우팅(`autoroute.rs` + `mepeng.rs` Auto-Crossing) | 장비/단말기 부재 시 명시적 에러 코드 |
| `AUTO_SLEEVES` | `AUTO_SLEEVES margin=50` | `mepeng::detect_bwo_openings` 기반 벽/슬래브 관통 슬리브 일괄 생성 | 이미 존재하는 동일 위치 슬리브는 중복 스킵 |

---

## 4. Phase 3 — 7대 결정적 BIM 품질·엔지니어링 게이트 및 0~100 스코어카드

- **대상 파일**: `src/bimcheck.rs`(신규)

| 게이트 | 검증 항목 | 근거 모듈 | 가중치 | 통과 기준 |
| :--- | :--- | :--- | :---: | :--- |
| Gate 1 | 건축 공간·개구부 정합성 | `drawcheck.rs` | 15 | 폐합 오류 0, 중복 벽 0, 미배치 개구부 0 |
| Gate 2 | MEP 연결성 | `drawcheck.rs` | 15 | `open_ends == 0`, 고립 단말 0 |
| Gate 3 | 3D 간섭 및 클리어런스 | `clash.rs` | 20 | `clash == 0`, 유지보수 여유 공간 미달 0 |
| Gate 4 | 덕트 풍량·유속 | `airflow.rs` | 15 | 과속 구간 0 (주덕트/지덕트 속도 기준 내) |
| Gate 5 | 수배관 Hazen-Williams 수리 | `mepeng.rs` | 10 | 유속·구배·관경 적합성 경고 0 |
| Gate 6 | 트레이 충전율·전압강하·BWO | `mepeng.rs` | 10 | 충전율 `<= 60%`, 전압강하 초과 0, BWO 누락 0 |
| Gate 7 | IFC4 왕복 무결성 & 예산 편차 | `openbim.rs`, `kestimate.rs` | 15 | `Qto_*` 수량 보존(오차 `< 1%`), 예산 편차 임계치 이내 |
| **합계** | | | **100** | **전체 필수 게이트 통과 및 총점 >= 90** |

### 4.1 기계 판독 가능 Defect JSON 스키마

```json
{
  "gate": "G3_CLASH",
  "severity": "error",
  "element_ids": [104, 219],
  "location_mm": [6200.0, 4150.0, 2750.0],
  "measured": 0.0,
  "threshold": 150.0,
  "unit": "mm",
  "message": "Supply duct clashes with fire pipe",
  "suggested_planscript": "RESIZE id=104 w=500 h=350\nMOVE id=219 dx=0 dy=0"
}
```

---

## 5. Phase 4 — 3종 CLI 역할 분담·적대적 교차 검증 및 자가 교정 상태 머신

```mermaid
stateDiagram-v2
    [*] --> Ingest
    Ingest --> DraftClaude : Brief/DXF/PNG/IFC4 정규화
    DraftClaude --> ApplySandbox : PlanScript 초안
    ApplySandbox --> GateEval : 드라이런 + 단일 Undo 커밋
    GateEval --> RepairCodex : 점수 < 90 또는 Error Defect 존재 (iter < K)
    RepairCodex --> ApplySandbox : Defect 기반 표적 수정 PlanScript
    GateEval --> VisualAuditAgy : 게이트 통과 또는 iter == K
    VisualAuditAgy --> RepairCodex : re-repair 지시 (iter < K)
    VisualAuditAgy --> Finalize : 승인(approve) 또는 상한 도달
    Finalize --> [*]
```

### 5.1 역할 분담 및 가용성 폴백

- **3종 가용**: `Claude`(브리프 분석·조닝·초안) -> `Codex`(Defect JSON 기반 표적 수정) -> `Antigravity`(뷰포트 PNG 시각 감사 및 최종 승인/재수정 지시).
- **2종 가용**:
  - `Claude + Codex`: `Codex`가 수정 및 최종 게이트 요약 담당.
  - `Claude + Antigravity`: `Claude`가 초안·수정, `Antigravity`가 시각 감사.
  - `Codex + Antigravity`: `Codex`가 초안·수정, `Antigravity`가 시각 감사.
- **1종 가용**: 단일 CLI가 초안 -> 수정 -> 요약 역할을 순차 수행(각 단계 프롬프트 및 JSON Schema 분리).
- **0종 가용 / `wasm32`**: 오프라인 결정적 규칙 기반 모드(`autobim.rs` 매크로 + `bimcheck.rs` 7대 게이트 + `mepeng.rs` Auto-Crossing/BWO 자동 수정만 수행).

### 5.2 안전 가드레일

- 최대 반복 상한 `K` (기본 3회), 총 실행 시간 상한(기본 600초), 점수 정체 감지(연속 2회 점수 미개선 시 중단).
- **롤백 가드**: 수정 적용 후 총점이 하락하거나 `error` 건수가 증가하면 해당 트랜잭션을 즉시 `UNDO`.
- **프롬프트 인젝션 방어**: 모든 에이전트 제안은 결정적 `planscript.rs` 파서와 드라이런 검증을 통과한 경우에만 샌드박스 모델에 커밋.

---

## 6. Phase 5 — 앱 내 'BIM 자율 설계 스튜디오' UI 및 헤드리스 배치 CLI

### 6.1 앱 내 UI (`BIM 자율 설계 스튜디오`)

- `NanumGothic` 안전 문자열 규칙을 준수하는 레이블/상태 문구 사용:
  - 브리프 입력 및 프리셋 버튼: `브리프 입력`, `프리셋: 오피스 1개층`, `프리셋: 기계실 배관`, `프리셋: 전장 트레이`
  - 다중 입력 첨부: `DXF/DWG 첨부`, `PNG 심볼 첨부`, `IFC4 참조 첨부`
  - 3종 CLI 상태/역할 배정: `Claude (초안)`, `Codex (수정)`, `Antigravity (시각 감사)`
  - 실시간 단계 및 7대 게이트 점수판: `Gate 1` ~ `Gate 7`, `총점: XX / 100`
  - PNG 감사 갤러리: `평면`, `아이소`, `간섭 상세`
  - 적용/취소: `변경 사항 미리보기`, `모델에 적용`, `취소`

### 6.2 헤드리스 배치 CLI

```text
bom_like_plan.exe --auto-bim <brief.json> --out <dir> [--max-iter 3] [--seed 42] [--offline]
```

- **종료 코드**: `0` = 목표 점수 통과 및 납품 패키지 생성 완료, `2` = 점수 미달(리포트 생성됨), `3` = 입력/스키마 오류, `4` = CLI 런타임/타임아웃 오류.
- **표준 BIM 납품 패키지(`--out <dir>`)**:
  - `model.planbom` (`model.rs` serde)
  - `model.ifc` (`openbim::export_ifc4`)
  - `model.step` (`stepout.rs`)
  - `issues.bcfzip` (`openbim::export_bcf_zip`)
  - `estimate.c3r.xml` (`kestimate::export_c3r_xml`)
  - `bom.csv` (`schedule.rs`)
  - `views/plan.png`, `views/iso.png`, `views/clash.png` (`mcp::render_viewport_png`)
  - `bim-verification-report.md` (`bimcheck.rs`)

---

## 7. Orca 멀티 워커 병렬 구현 DAG, 인수 기준, 리스크 완화 및 체크리스트

### 7.1 병렬 구현 DAG (파일 소유권 비중복)

- **Tier 1 (병렬)**:
  - Worker A: `src/bimcheck.rs` (7대 게이트, 스코어카드, Defect JSON, 단위 테스트)
  - Worker B: `src/autobim.rs` (다중 입력 정규화, 매크로 계획 생성, 단위 테스트)
  - Worker C: `src/aicli.rs`, `src/mcp.rs` (`--mcp-sandbox`, 3종 CLI 플래그/JSON Schema/스트림 파싱, `agy` 임시 워크스페이스, 프로세스 트리 종료)
- **Tier 2 (통합)**:
  - Worker D: `src/planscript.rs` (4대 매크로), `src/aiauto.rs` (상태 머신 및 'BIM 자율 설계 스튜디오' UI), `src/main.rs` (`--mcp-sandbox`, `--auto-bim`), `src/app.rs`
- **Tier 3 (QA·문서)**:
  - 5대 품질 게이트 검증 및 `--auto-bim` E2E 인수 테스트, README 동기화

### 7.2 5대 품질 게이트 및 인수 기준

- [x] `cargo test` 전체 통과
- [x] NWD 12종 게이트 통과
- [x] `cargo build --release` 성공
- [x] `cargo check --target wasm32-unknown-unknown` 성공 (로컬 CLI/MCP 스텁 유지)
- [x] `git status` 청결 확인
- [x] `--auto-bim` E2E: 샘플 `brief.json` 실행 시 납품 패키지 9종 생성 및 `bim-verification-report.md` 내 7대 게이트 점수 출력 (총점 `88.0 / 100.0`, 등급 `B`, 목표 `80.0` 통과, 종료 코드 `0`)

### 7.3 주요 리스크 및 완화

| 리스크 | 완화 방안 |
| :--- | :--- |
| `agy` 16KB `-p` 절단 및 멀티바이트 패닉 | 임시 스냅샷 워크스페이스(`--add-dir`)로 전환하여 `-p`는 짧은 지시문만 전달 |
| `codex` `-c` deprecated 변경 | 향후 버전 변경에 대비해 `--output-schema`, `--json`, `-i`, `--ephemeral` 중심의 표준 인터페이스로 분리 |
| 에이전트 무한 수정 루프 / 점수 악화 | 최대 반복 `K`회, 정체 감지, 점수 하락 시 즉시 `UNDO` 롤백 가드 |
| Windows 손자 프로세스 잔류 | `CREATE_NEW_PROCESS_GROUP` + `taskkill /PID <pid> /T /F` 정리 |
| `wasm32` 빌드 깨짐 | 신규 CLI/MCP/파일 IO 코드는 `#[cfg(not(target_arch = "wasm32"))]`로 격리하고 오프라인 규칙 기반 스텁 제공 |

### 7.4 단계별 구현 체크리스트

- [x] Phase 1: `mcp.rs` `--mcp-sandbox` 경로 격리 및 권한 등급 구현
- [x] Phase 1: `aicli.rs` `agy` 임시 워크스페이스, JSON Schema, `stream-json` 파싱, 프로세스 트리 종료 구현
- [x] Phase 2: `autobim.rs` 다중 입력 변환 및 `planscript.rs` 4대 매크로 구현
- [x] Phase 3: `bimcheck.rs` 7대 게이트·0~100 스코어카드·Defect JSON 구현
- [x] Phase 4: 3종 CLI 상태 머신, 폴백 규칙, 롤백 가드 구현
- [x] Phase 5: 'BIM 자율 설계 스튜디오' UI 및 `--auto-bim` 배치 CLI·납품 패키지 구현
- [x] QA: 5대 품질 게이트 및 E2E 인수 테스트 완료
