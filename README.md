# PlanBOM

**한국어** · [English](README.en.md) · [中文](README.zh-CN.md) · [日本語](README.ja.md)

**건축·기계·전기 설비(MEP) 평면·3D 작도 및 물량표(BOM) 산출 도구**

평면도와 3D 뷰를 나란히 보며 벽체·덕트·배관·전장 설비를 그리면, 그린 모델에서 곧바로 물량표(BOM)와 부자재·금액 집계를 뽑아 주는 설계 보조 프로그램입니다. 설치 없이 브라우저에서 바로 여는 단일 HTML 웹판과 Direct3D 12 기반 Windows 네이티브 앱을 모두 지원합니다.

[바로 실행하기](#바로-실행하기) · [설계 및 산출 흐름](#설계-및-산출-흐름) · [직접 빌드](#직접-빌드) · [구성 및 라이선스](#구성-및-라이선스)

![PlanBOM 실행 화면. 상단 리본 메뉴 아래 좌측 속성·탐색기 패널, 중앙 3D 등각 설비 뷰, 우측 1층 HVAC 평면 도면이 나란히 배치되어 있습니다.](docs/screenshot.png)

## 바로 실행하기

- **브라우저 단일 파일 실행 (설치 불필요)**: [`web/PlanBOM.html`](web/PlanBOM.html) 파일을 내려받아(Download raw file) 더블 클릭하면 인터넷 연결이나 별도 서버 없이 브라우저에서 즉시 열립니다.
- **Windows 데스크톱 실행**: 아래 [직접 빌드](#직접-빌드) 절차로 `wgpu`(Direct3D 12, 드라이버 호환 시 OpenGL 폴백) 기반 네이티브 실행 파일을 생성합니다.

## 설계 및 산출 흐름

1. **도면을 밑그림으로 깔고 건축·설비 요소를 작도합니다.** 구형 CP949 한글 인코딩을 포함한 DWG/DXF 도면을 불러와 바탕에 깔고, 리본 메뉴와 단축키(`WA` 벽, `DT` 덕트, `PI` 배관, `AT` 에어 터미널, `ME` 장비, `DI` 치수)로 벽·문·창·기둥과 덕트·배관·케이블 트레이·조명을 배치합니다.
2. **평면 뷰와 3D 뷰를 나란히 대조하며 치수·부품을 검증합니다.** 프로젝트 탐색기와 속성 창에서 층별 뷰 축척·상세 수준을 전환하고, 치수 기반 3D 부품을 직접 모델링해 `STL` / `OBJ` / `glTF` 포맷으로 내보낼 수 있습니다.
3. **물량표(BOM)와 금액 집계를 자동으로 생성하고 CSV로 내보냅니다.** 기본적으로 외부 AI 연결 없이도 작도된 모델만으로 행거·보온재·댐퍼·밸브 등 부자재와 단가를 포함한 BOM 초안 및 덕트·배관·피팅 집계표를 산출합니다.

### 선택적 AI BOM 초안 보조

환경 설정에서 AI 초안 기능을 켜고 Anthropic Claude API 키를 입력해 연결을 확인하면, 품목·규격·수량 요약만을 바탕으로 보강된 BOM 초안을 받을 수 있습니다. 도면 원본 전체는 전송하지 않으며, API 키는 사용자가 저장을 선택한 경우에만 로컬 PC에 보관됩니다.

### AI CAD · 자동 라우팅 · STEP · MCP

- **멀티 AI CLI 연동 및 작업 자동화**: 로컬에 설치된 Claude · Codex · Antigravity CLI를 연결해 역할 분담과 교차 검증을 자동화합니다.
- **`PlanScript` 명령줄 및 AI 제도 코파일럿**: 하단 콘솔에서 명령어와 마우스 작도·배열 Echo를 주고받고, Text-to-MEP 코파일럿으로 2D/3D 고스트 프리뷰 및 선택 요소 컨텍스트 기반 설계를 수행합니다.
- **내장 MCP 서버 (`--mcp`)**: 실행 중인 GUI에 루프백 브리지로 연결하거나(`--mcp-standalone` 시 헤드리스), `get_selection` · `select_elements` · `export_planscript` · `export_step` 도구를 제공합니다.
- **판금 전개 BOM · 자동 라우팅 · STEP 내보내기**: 덕트 판금 두께별 전개 BOM, 장애물 회피 직교 자동 라우팅(`ROUTE` / `AUTOROUTE` / `AUTOSIZE`), 순수 Rust ISO 10303-21 `STEP`(`.step`) 3D CAD 내보내기를 데스크톱과 웹에서 동일하게 지원합니다.

### Wave 3 확장 기능 (적산 · OpenBIM · MEP 엔지니어링 · 도면 인식)

- **한국형 3분할 일위대가 & C3R 적산 (`kestimate`)**: 재료비/노무비/경비 3분할 일위대가, 고소 할증, 보온·도장·관통 슬리브 동시 산출, 원가계산서 갑지 및 조달청 C3R XML/CSV 내보내기를 지원합니다.
- **OpenBIM `IFC4` 입출력 & `BCF 2.1` 간섭 리포트 (`openbim`)**: 순수 Rust 기반 `IFC4`(`.ifc`) 내보내기/가져오기(`Qto_*` 포함) 및 오프스크린 PNG 스냅샷이 내장된 `BCF 2.1`(`.bcfzip`) 간섭 이슈 패키징을 제공합니다.
- **수배관·전장 계산 & 자동 우회/입상/관통 BWO (`mepeng`)**: Hazen-Williams 수배관 마찰손실 계산·관경 자동 반영, 케이블 트레이 60% 채움률 경고·전압강하 검토, 간섭 우회(`AUTOCROSS`), 층간 입상(`RISER`), 벽 관통 개구부(`BWO`) 자동 검출을 지원합니다.
- **PNG 도면 밑그림 · 심볼 인식 · 리비전 비교 (`revdiff`)**: PNG 래스터 밑그림 디코딩·2점 스케일 보정, 템플릿 NCC/NMS 심볼 일괄 배치, 구/신버전 프로젝트 VE 리비전 증감 비교를 제공합니다.

## 직접 빌드

[Rust](https://rustup.rs) 툴체인(Edition 2021)이 설치된 환경에서 저장소 루트 기준으로 빌드합니다.

```powershell
cargo build --release
.\target\release\bom_like_plan.exe
```

WebAssembly 기반 단일 웹 파일(`web/PlanBOM.html`)을 다시 패키징하는 절차는 [`web/README.md`](web/README.md)에 정리되어 있습니다.

## 구성 및 라이선스

- [`src/`](src/): `eframe` / `egui` 리본 인터페이스, 2D 평면·3D 등각 렌더러, DWG/DXF 파서, 규칙 기반 및 Claude 연동 BOM 산출 엔진
- [`web/`](web/): WebAssembly 번들을 내장한 오프라인 단일 실행 파일([`web/PlanBOM.html`](web/PlanBOM.html))과 웹 패키징 스크립트
- [`assets/fonts/`](assets/fonts/): 한/영 UI 전환(`한/EN`) 및 도면 표기용 나눔고딕(NanumGothic) 글꼴 — SIL Open Font License 1.1([`assets/fonts/OFL.txt`](assets/fonts/OFL.txt))에 따라 함께 배포합니다.

## Wave 4 자율 BIM 설계·검증 기능

- **BIM 자율 설계 스튜디오**: Claude·Codex·Antigravity 3종 CLI 연동 초안 생성·결함 수정·시각 감사 폐루프 UI (오프라인 결정적 폴백 지원)
- **7대 BIM 품질 게이트**: 공간 정합성·MEP 연결성·3D 간섭·덕트 유속·수배관 수리·케이블 트레이/BWO·IFC4 왕복 무결성/예산을 0~100점으로 채점
- **PlanScript 고수준 매크로**: `ZONE_FLOOR`, `AUTO_TERMINALS`, `AUTO_MEP_SYSTEM`, `AUTO_SLEEVES`
- **샌드박스 MCP 및 배치 CLI**: `--mcp-sandbox <dir>` 격리 브리지와 `--auto-bim <brief.json> --out <dir>` 헤드리스 납품 패키지 9종 생성

## Wave 5 Grade-A 자율 BIM·납품 패키지 기능

- **벡터 PDF 실시설계 도면·계통도(`src/pdfplot.rs`)**: 순수 Rust PDF 1.4 벡터 엔진으로 다중 페이지 시트(평면·계통도·일람표·범례) 출력
- **스풀/소방/내진 적산 및 C3R(`src/fabspool.rs`, `src/kestimate.rs`)**: 정척 분할·피팅·스풀 번호(`spool-schedule.csv`), 방화댐퍼(FD)·내진 버팀대 일위대가 연동
- **NWD/IFC Tie-In 및 링크 간섭 검증**: 기존 설비 장애물 회피·Tie-In 자동 라우팅 및 Gate 3 링크 모델 간섭 `0건` 검증
- **Grade-A 다층 자율 BIM(`--auto-bim`)**: `AUTOSIZE DUCT`/트레이 전압강하 자동 보정, `agent-trace.jsonl` 감사 트레이스 및 단일 `delivery-package.zip` 번들링

## Wave 6 실시설계 도면·엔지니어링·4D/OpenBIM 고도화

- **순수 Rust 한글 벡터 PDF 및 제작도(`src/pdfplot.rs`, `src/fabspool.rs`)**: 한글 벡터 아웃라인 폴백, 종·횡단면도, 기계실 확대도, 스풀 아이소메트릭 제작도(`spool_iso`) 출력
- **27종 내장 MCP 도구(`src/mcp.rs`)**: 기존 18종에 PDF 플롯·스풀 분석·C3R·IFC4/BCF·Tie-In 라우팅·다층 샤프트·리비전 Diff·납품 ZIP 도구 9종 추가
- **최불리 경로 엔지니어링(`src/mepeng.rs`, `src/airflow.rs`)**: 팬 정압(ESP)·펌프 양정(TDH), 밸런싱 밸브(`BV`/`PICV`) 추천 및 덕트 NC 간이 소음 평가
- **IFC4 포트 위상·리비전 VE 증감표(`src/openbim.rs`, `src/revdiff.rs`)**: `IFCDISTRIBUTIONPORT`/`IFCRELCONNECTSPORTS`/`Pset_PlanBOM_MEP` 왕복 보존 및 공종별 공사비 증감(`delta_krw`) 산출
- **4D 공정·조달 일정 및 특수 시설 프리셋(`src/kestimate.rs`, `src/autobim.rs`)**: `schedule-4d.csv`(총 공종일·투입 인일·스풀 선발주), `DataCenterN1`/`HospitalClean` 프리셋 및 **13종+ZIP** 표준 납품 번들

## Wave 7 엔지니어링·법규·OpenBIM·3D 시각화 확장

- **열부하 · 내재 탄소 · 기계설비법 TAB (`hvacload`)**: ASHRAE 실별 냉난방 열부하(`W/m2`)를 기반으로 `CMH`/`LPM`을 자동 역산하고, ICE DB 계수 기반 내재 탄소(`kgCO2e`) 집계 및 기계설비법 `TAB` 밸런싱 기록표(`tab-balancing-sheet.csv`)를 출력합니다.
- **KEC 232.3.9 분전반 부하계산 & 단선결선도 SLD (`kecpanel`, `pdfplot`)**: 간선/분기 누적 전압강하 판정, `MCCB`/`ELCB` 차단기(`AT/AF`)·케이블 규격 자동 선정(`panel-schedule.csv`) 및 벡터 PDF 단선결선도(SLD) 시트를 생성합니다.
- **NFPC 103 소방 수리계산 & Hunter FU/DFU (`nfpc`, `mepeng`)**: 최불리 말단 스프링클러 방수압(`>= 0.1 MPa`)·방수량(`>= 80 L/min`) 검증 및 위생기구 `Hunter FU`/`DFU` 동시사용유량(`LPM`) 산출을 지원합니다.
- **COBie 2.4 & BCF 2.1 역임포트 (`openbim`, `ziputil`)**: COBie 2.4 8대 필수 시트(`cobie-2.4.json`) 내보내기 및 외부 BIM 도구의 `.bcfzip` 역임포트(`import_bcf_zip`)를 순수 Rust로 제공합니다.
- **3D `Section Box` & 엔지니어링 히트맵 (`view3d`)**: 3D 뷰포트 XYZ 클리핑 박스 및 유속·압력손실·전압강하·공사비·내재 탄소 컬러 히트맵 오버레이를 지원합니다.
- **MCP 33종 & 16종 + ZIP 납품 패키지 (`mcp`, `autobim`)**: 내장 MCP 도구가 총 33종으로 확장되었으며, `--auto-bim` 실행 시 16종 납품 파일과 `delivery-package.zip`(16개 엔트리)을 일괄 생성합니다.
