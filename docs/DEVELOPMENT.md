# PlanBOM 개발 안내 (다른 PC에서 이어서 작업하기)

이 문서만 보고 새 Windows PC에서 PlanBOM을 받아 빌드하고, 시험하고, 남은 일을 이어 갈 수 있게 정리했습니다. 명령은 모두 PowerShell에서 저장소 루트(`Cargo.toml`이 있는 폴더)를 기준으로 씁니다.

- 계획과 지난 기록: [plans/README.md](plans/README.md)
- 참고 명세: [reference/](reference/) (Wave 3 IFC4·BCF, Wave 7 열부하·KEC·NFPC, COBie·BCF·TAB)
- NWD 샘플과 시험 결과: [nwd-samples/README.md](nwd-samples/README.md)
- 사용법과 알려진 한계: [../README.md](../README.md)

## 1. 준비물

| 도구 | 판 | 설치 |
| :--- | :--- | :--- |
| Git | 아무 최신판 | `winget install Git.Git` |
| Rust (rustup) | 1.100.1에서 확인 | `winget install Rustlang.Rustup` 뒤 `rustup default 1.100.1` (최신 stable도 될 것으로 보지만 확인한 판은 1.100.1) |
| MSVC C++ 빌드 도구 | Visual Studio 2022 Build Tools | `winget install Microsoft.VisualStudio.2022.BuildTools --override "--add Microsoft.VisualStudio.Workload.VCTools --includeRecommended --passive"` (MSVC 링커와 Windows SDK) |
| wasm32 대상 | | `rustup target add wasm32-unknown-unknown` |
| wasm-bindgen-cli | **0.2.130** (Cargo.lock의 `wasm-bindgen`과 같아야 함) | `cargo install wasm-bindgen-cli --version 0.2.130 --locked` (웹 재패키징 때만 필요) |

선택:

- `claude`, `codex`, `agy` CLI: 앱의 AI 작업 자동화와 BIM 자율 설계 스튜디오의 AI 수정에만 씁니다. 없어도 빌드와 시험은 모두 됩니다(시험은 설치된 AI 프로그램을 쓰지 않습니다).
- Python 3(표준 라이브러리만): `scripts/ifc_check.py`로 내보낸 IFC를 따로 검사할 때만. `python scripts\ifc_check.py FILE.ifc` (위반이 있으면 종료 코드 1).

디스크: 저장소 약 90 MB(`.git` 포함), 크레이트 내려받기(`CARGO_HOME`) 약 0.5 GB, 아래 명령을 모두 돌린 뒤의 `target\` 약 6.5 GB(debug 5.0, release 0.95, wasm32 0.46, 웹 0.12), NWD 샘플 29 MB. 여유를 10 GB 이상 두세요.

## 2. 받기, 빌드, 실행

```powershell
git clone https://github.com/crisious/planbom.git
cd planbom
rustup target add wasm32-unknown-unknown
cargo build --release
.\target\release\bom_like_plan.exe
```

- **저장소와 `CARGO_HOME`을 `%TEMP%`(`AppData\Local\Temp`) 아래에 두지 마세요.** Windows 저장소 센스가 Temp에서 수정일이 약 7일 지난 파일을 지우는데, 내려받아 푼 크레이트 파일은 원래의 오래된 수정일을 가지므로 빌드 중에 사라집니다. 이 문서를 확인할 때 실제로 `LNK1181: 'windows.0.52.0.lib'를 열 수 없습니다`, `failed to find ab_glyph v0.2.33 in path source`로 멈췄습니다. 그런 오류가 나면 `CARGO_HOME\registry\src`를 지우고 다시 빌드합니다.
- 처음 빌드는 크레이트를 내려받고 모두 컴파일하므로 오래 걸립니다(이 문서를 확인할 때 빈 `CARGO_HOME`에서 `-j 2`로 잰 값: 크레이트 받기 포함 약 4분). 메모리가 적으면 `cargo build --release -j 2`처럼 작업 수를 줄입니다.
- 예제는 앱의 `파일 > 예제 자료실`에 있습니다. `examples/`의 DWG·DXF 3개만 파일이고, 나머지는 `src/sample.rs`, `src/examples.rs`가 만듭니다.

## 3. 시험 (바꾼 뒤 늘 이 순서로)

### 3.1 전체 시험

```powershell
cargo test 2>&1 | Tee-Object -FilePath $env:TEMP\planbom-test.log
Select-String -Path $env:TEMP\planbom-test.log -Pattern '^test result'
```

- 기대값: 모든 `test result` 줄이 `ok`, `test result` 줄은 두 개입니다. 본체 **1,454 통과 / 0 실패 / 26 무시**와 명령줄 시험(`tests/cli.rs`) **10 통과**(모두 1,464 통과). 처음에는 debug 빌드를 포함해 약 10분(`-j 2`), 시험 실행만은 약 45초입니다.
- 무시되는 26개는 NWD 실파일 17개, 50층 50회 실행처럼 오래 걸리는 것, 보고용 출력, 실제 API 키가 필요한 것입니다.
- `three_local_programs…` 시험은 PC에 부하가 크면 가끔 시간 초과로 실패합니다. 그때는 그 시험만 한 번 더 돌려 두 결과를 함께 적습니다.

### 3.2 경고 0 확인 (데스크톱과 웹)

```powershell
cargo build --release 2>&1 | Select-String -Pattern '^warning' 
cargo build --release --target wasm32-unknown-unknown 2>&1 | Select-String -Pattern '^warning'
```

두 줄 모두 아무것도 나오지 않아야 합니다. wasm32 릴리스 빌드는 처음에 약 2분 15초 걸렸습니다(`-j 2`).

### 3.3 NWD 실파일 시험 (공개 샘플 12개)

```powershell
powershell -ExecutionPolicy Bypass -File scripts\get-nwd-samples.ps1
$env:NWD_FILES = "$PWD\nwd-samples\files-downloaded-12.txt"
cargo test nwd:: -- --include-ignored
Remove-Item Env:NWD_FILES
```

- 스크립트는 [nwd-samples/manifest.json](nwd-samples/manifest.json)의 주소에서 12개(약 30 MB)를 `nwd-samples\`(git에 올리지 않음)로 받고 SHA-256을 확인한 뒤, `이름|절대경로` 목록 파일을 BOM 없이 씁니다. 이미 있고 지문이 맞으면 다시 받지 않습니다. 지문이 다르거나 주소가 없어졌으면 그 파일을 적고 종료 코드 1로 끝납니다.
- `NWD_FILES`에는 목록 파일의 **경로**를 줍니다(목록 내용이 아님).
- 기대값: `NWD_FILES: 12 files opened`, **33 통과 / 0 실패**. 샘플 받기 약 6초, 시험 약 2초(3.1 뒤라 다시 빌드하지 않음).
- 소유자의 큰 NWD 2개(`exist_3d_Model.nwd` 482.9 MB, `new_3d_model.nwd` 162.4 MB)는 공개하지 않습니다. 필요하면 소유자에게 받아 `examples\`에 두고(git이 무시함) 목록 파일에 두 줄을 더한 `files-all-14.txt`를 만들어 씁니다.

### 3.4 자동 설계 한 번 돌려 보기

```powershell
'{"levels":3}' | Set-Content -Encoding ascii $env:TEMP\planbom-b3.json
.\target\release\bom_like_plan.exe --auto-bim $env:TEMP\planbom-b3.json --out $env:TEMP\planbom-b3
$LASTEXITCODE
```

- 종료 코드 3은 `조건부`(가정값이 들어 있음)로, 보통 실행의 정상 결과입니다. 출력 폴더에 납품 파일 26개와 ZIP 1개가 생깁니다. `bim-verification-report.md`에서 점수, 판정, 결함을 봅니다.
- 점수만 보고 동작한다고 판단하지 마세요(5절). 확인한 대표 견적: 기본 123,491,333원, 1층 197,160,635원, 3층 596,045,116원, 예산판 128,811,618원.

### 3.5 웹판 다시 만들기 (배포할 때만)

```powershell
cargo install wasm-bindgen-cli --version 0.2.130 --locked
powershell -ExecutionPolicy Bypass -File web\build-web.ps1
```

- `web\PlanBOM.html` 하나를 다시 씁니다(약 7.75백만 바이트, 7.4 MB). `wasm-bindgen-cli` 설치 약 1분 45초, `build-web.ps1` 약 3분(`-j 2`). PC마다 빌드 경로가 달라 바이트까지 같은 파일이 나오지는 않습니다.
- **배포할 때만** 합니다. 시험 삼아 만들었으면 `git checkout -- web/PlanBOM.html`로 되돌립니다. 웹판은 커밋 하나에 한 번, 소유자가 배포를 정했을 때만 바꿉니다.
- 만든 뒤 `/*@@GLUE@@*/`, `@@WASM@@` 자리 표시가 남지 않았는지, 이 PC의 사용자 이름이 들어가지 않았는지 확인합니다(스크립트가 홈 폴더를 `~`로 바꿔 줍니다).

## 4. 코드 지도 (`src/`, 파일 149개, 약 15만 8천 줄)

모든 모듈은 `src/main.rs`에 `mod`로 등록되는 한 크레이트(`bom_like_plan`)입니다. 데스크톱과 웹(wasm32)이 같은 코드를 쓰고, 다른 곳은 `src/platform.rs`와 `#[cfg(target_arch = "wasm32")]`로 나눕니다.

| 영역 | 파일 | 하는 일 |
| :--- | :--- | :--- |
| 시작과 화면 | `main.rs`, `app.rs`, `ribbon.rs`, `panels.rs`, `start.rs`, `options.rs`, `theme.rs`, `icons.rs`, `i18n.rs`, `platform.rs` | 명령줄 인수(`--auto-bim`, `--mcp*`, `--screenshot --demo`), 앱 상태, 리본과 창, 시작 화면, 설정, 글꼴과 색, 한/영 문구 `t("한국어","English")`, 데스크톱과 웹의 파일 입출력 차이 |
| 모델과 보기 | `model.rs`, `plan.rs`, `view3d.rs`, `raster.rs`, `drawcheck.rs`, `tags.rs`, `undo.rs`, `array.rs`, `solids.rs`, `heat.rs` | 층·요소 자료 구조, 평면 작도, 3D(단면 상자, 히트맵), GPU 없이 그리는 큰 모델 그림, 그리기 정점 한도 점검, 실 이름 자리, 되돌리기, 배열 복사, 내보내기용 입체, 히트맵 값 |
| 도면과 밑그림 | `cad/` (`dwg.rs`, `dxf.rs`, `walls.rs`, `symbols.rs`), `underlay.rs`, `cadqty.rs`, `convert.rs`, `revdiff.rs` | DWG R13~2018·DXF 읽기(CP949 포함), 밑그림 배치, 심볼·물량 세기, 선에서 벽·덕트로 바꾸기, PNG 밑그림과 리비전 비교 |
| Navisworks | `nwd/` (`container.rs`, `object.rs`, `tree.rs`, `frags.rs`, `geom.rs`, `write.rs`, `check.rs`), `nwlink.rs`, `nwimport.rs`, `nwview.rs`, `nwqty.rs`, `nwbuild.rs`, `nwplant.rs`, `nwui.rs`, `nwsample.rs` | NWD/NWC 읽기와 쓰기, 실파일 시험(`check.rs`, `NWD_FILES`), 링크 모델의 분류·보기·물량, 편집 요소로 바꾸기, 플랜트(E3D/PDMS)·IFC 출신 모델 정리 |
| 설비 계산 | `mepnet.rs`, `mepnet/graph.rs`, `airflow.rs`, `airflow/`, `mepeng.rs`, `mepdim.rs`, `hvacload.rs`, `hvacload/loads.rs`, `kecpanel.rs`, `nfpc.rs`, `coverage.rs`, `clash.rs`, `riser_match.rs`, `engineering.rs` | 계통 연결망, 풍량·덕트 크기·ESP·NC, 수배관·트레이·BWO·입상, 관 치수, 열부하, KEC 분전반·차단기·단락·SLD 자료, NFPC 103 소방 수리, 살수 범위, 간섭, 입상 짝짓기, 선택 입력값의 한 스키마 |
| 물량과 견적 | `schedule.rs`, `aibom.rs`, `kestimate.rs`, `fabspool.rs`, `autoroute.rs`(판금 BOM) | BOM과 단가, AI BOM 초안, 3분할 일위대가·C3R·4D 공정, 스풀·이음쇠·방화댐퍼·내진 버팀대 |
| 내보내기와 OpenBIM | `pdfplot.rs`, `dxfout.rs`, `stepout.rs`, `p21.rs`, `openbim.rs`, `cobie.rs`, `xmlmini.rs`, `ziputil.rs`, `delivery_file.rs` | 벡터 PDF 도면(한글 윤곽선), DXF, STEP, IFC4 입출력, BCF 2.1 쓰기와 읽기, COBie 2.4, ZIP·CRC-32, 납품 파일 쓰기 권한 |
| 자동 설계와 점수 | `autobim.rs`, `autobim/repair.rs`, `brief.rs`, `brief_old_reader.tsv`, `floorplan.rs`, `bimcheck.rs`, `runtable.rs` | `--auto-bim`과 스튜디오, 브리프(JSON과 한국어 문장) 읽기, 층 배치, 8개 게이트 14개 항목 채점과 판정, 층별 실행 기록 |
| AI와 명령 | `aicli.rs`, `aicli/`, `aiauto.rs`, `aicopilot.rs`, `planscript.rs`, `planscript/`, `mcp.rs`, `mcp/` (`protocol.rs`, `bridge.rs`), `parts.rs` | claude·codex·agy 실행, AI 작업 자동화 창, 코파일럿, PlanScript 명령, 내장 MCP 서버(도구 35개, `--mcp`, `--mcp-standalone`, `--mcp-sandbox`), 부품 모델링 |
| 예제와 시연 | `sample.rs`, `examples.rs`, `demo.rs`, `demo_coord.rs`, `demo_drawings.rs`, `demo_nwd.rs`, `uipng.rs` | 예제 프로젝트, `--screenshot FILE.png --demo=NAME` 시연(그림은 `shots/`, git이 무시함), 시험용 화면 그림 |
| 시험 | `*_tests.rs`, `tests07/`, `tests4c/`, `tests5b/`, `../tests/cli.rs` | 단위·회귀 시험(모듈 안의 `#[cfg(test)]`도 많음), 실행 파일을 띄우는 명령줄 시험 10개 |

저장소의 다른 폴더: `web/`(웹판과 `build-web.ps1`, `template.html`), `assets/fonts/`(나눔고딕, OFL), `examples/`(공개 도면 3개), `docs/`(이 문서, 계획, 명세, NWD 샘플 목록, 화면 그림), `scripts/`(`get-nwd-samples.ps1`, `ifc_check.py`), `tests/`(명령줄 시험).

## 5. 지켜야 할 규칙

1. **순수 Rust.** 외부 C/PDF/CAD 라이브러리를 더하지 않습니다. PDF, IFC, STEP, ZIP, NWD, DWG 모두 직접 구현합니다.
2. **경고 0.** 데스크톱 릴리스와 `wasm32-unknown-unknown` 빌드 모두 경고가 없어야 합니다. 파일·프로세스·스레드처럼 웹에 없는 것은 `#[cfg(not(target_arch = "wasm32"))]`로 막고 웹 쪽도 경고 없이 둡니다.
3. **글꼴에 있는 글자만 UI에 씁니다.** 내장 나눔고딕에 있는 한글, ASCII 영숫자, 기본 기호만 씁니다(가운뎃점 대신 `/`나 쉼표). `theme::tests::every_sign_in_the_interface_can_be_drawn` 시험이 지킵니다.
4. **README는 4개 국어를 함께 고칩니다.** `README.md`, `README.en.md`, `README.ja.md`, `README.zh-CN.md`의 내용이 같아야 합니다.
5. **시험과 기준을 느슨하게 하지 않습니다.** 실패하는 시험의 기대값을 바꾸거나 한도를 늘려서 통과시키지 않습니다. 실패는 `if let Ok`나 `unwrap_or_default`로 삼키지 않고 문제 목록에 남깁니다.
6. **점수만 보고 동작한다고 판단하지 않습니다.** 예전에 빈 모델도 100점을 받은 적이 있습니다. 계산값, 입력이 반영됐는지, 호출 경로를 코드와 산출물(보고서, CSV, PDF, 그림)로 직접 봅니다. 화면은 실제 창을 띄워 확인합니다.
7. **웹 재패키징은 배포할 때만.** `web/PlanBOM.html` 재패키징, 커밋, 푸시는 소유자가 정했을 때만 합니다.
8. **저장소는 공개입니다.** 비밀값, 이 PC의 경로와 사용자 이름, 소유자의 NWD를 올리지 않습니다. 파일은 하나씩 지정해 스테이징합니다(`git add -A` 금지). 커밋 메시지는 `PlanBOM: ...` 형식의 한국어입니다.
9. **글 파일에 BOM을 넣지 않습니다.** Windows PowerShell 5.1의 `Set-Content -Encoding UTF8`은 BOM을 붙입니다. `NWD_FILES` 목록이나 커밋 메시지 파일은 `[IO.File]::WriteAllText(..., (New-Object Text.UTF8Encoding($false)))`로 씁니다.
10. **저장되는 구조체에 필드를 더하면 `#[serde(default)]`.** 예전 프로젝트 파일이 그대로 열려야 합니다.

## 6. 정해진 설계 결정과 이유

지금 코드에 들어 있고, 바꾸려면 소유자와 다시 정해야 하는 것만 적었습니다.

**견적**

- 이음쇠는 계통과 높이로 나눈 연결 마디마다 한 번(그 마디에서 번호가 가장 작은 구간에) 셉니다. 가지 관경만 다른 이경 티에는 레듀서를 더하지 않습니다. 같은 이음쇠를 두 번 세지 않으려는 것입니다.
- 모서리에서 바로 내려가는 곳은 이음쇠 2개로 세되, 공조기 안에서 갈라지는 덕트는 1개로 셉니다. 기구 중심이 본선 가장자리에서 50 mm 안에 있는 짧은 토막은 따로 세지 않습니다. 한 장비에 여러 구간이 닿으면 장비와 가까운 쪽을 고릅니다.
- 견적에 케이블과 차단기 줄은 넣지 않습니다(분전반 일람에만 나옴).

**전기 (KEC 분전반)**

- 건물 인입 전류가 차단기 표의 최대값 800AT를 넘으면 위반으로 감점하지 않습니다. 차단기 칸에 `표 범위 밖`(OUT_OF_RANGE)을 적고 판정에 `수전 방식 확인` 항목(조건부)을 더합니다. 저압으로 받을 수 없는 규모일 수 있어 설계자가 수전 방식을 정해야 하기 때문입니다. 800AT 이하에서 인입이 기준에 맞지 않으면 `KEC_INCOMER_NG` 위반입니다. 고압 수전(`supply_mode hv`)이면 고압 한도로 다시 판정하고, 주차단기가 800AT를 넘으면 `변압기 2차 주차단기 선정 확인`을 적습니다.
- 분전반의 주 차단기나 분기가 800AT를 넘으면 위반입니다.
- 단락전류는 모든 차단기를 그 자리의 단락전류(변압기 리액턴스 + 인입·간선 케이블의 20 °C 저항)와 견줍니다. 간선 길이가 가정이나 추정이면 확인 알림을, 자료가 없으면 `SC_NOT_CALCULATED`를 냅니다. 고압 수전의 인입 차단기는 변압기 2차 값으로 판정하고, 간선 시작점 차단기는 판정하지 않고 필요한 차단용량을 글로 알립니다. 전압 계수는 넣지 않되 여유가 10% 미만이면 알립니다.
- 소방·비상 부하는 `EM=1`/`EM=0` 태그가 먼저이고, 없으면 이름의 낱말(FIRE, FP, SPRINKLER, EMERGENCY/EXIT LIGHT, EXIT SIGN, 소화, 소방, 제연, 배연, 스프링클러, 유도등, 비상조명, 비상등. 소화기는 제외)로 찾습니다. 이름으로만 찾은 것은 감점 없이 확인 알림만 냅니다.

**자동 설계 브리프**

- 예전 해석기가 잘못 읽던 표현(`배관 필요 없음`, `3개층` 등)은 새로 해석하지 않고 늘 입력 오류로 멈춥니다. 대신 `배관 제외`, `지상 3층`처럼 고쳐 쓸 말을 알립니다. 틀리게 읽은 채 모델을 만드는 것보다 멈추는 편이 안전하기 때문입니다.
- 한국어 문장 미리보기는 이미 쓴 조건을 바꾸거나 철회하는 문장을 적용하지 않고, 이전 조건과 새 문장을 함께 보여 주며 확인만 요청합니다.
- 실행 기록 파일의 키가 앞뒤 빈칸이나 대소문자만 다르면 읽지 않고 바른 이름을 알립니다.
- 가정값으로 계산한 항목이 하나라도 있으면 판정은 `조건부`입니다. 평가하지 못한 항목은 0점으로 분모에 남습니다. 점수가 높아도 가정값이 섞인 결과를 합격으로 보이지 않으려는 것입니다.

**도면 (PDF)**

- 상세도는 그리는 것이 모두 같은 층만 묶습니다. 배관 지름 하나만 달라도 따로 그립니다(그래서 10층 예제는 상세도 60장, 모두 85장). 태그만 다르면 묶고 `층별 태그` 표를 붙입니다.
- BWO 번호는 생략하지 않습니다. 자리가 없으면 지시선으로, 그래도 없으면 일람표에 적습니다. 그 대신 덕트·배관 표기 생략이 3%쯤 늘어난 것은 받아들였습니다.
- `views/plan.png`는 바닥 높이가 0 이상인 가장 낮은 층 하나만 그립니다. 1:150 축척과 A2 종이는 넣지 않습니다.

**3D와 파일 교환**

- 깊이 차가 0.2 mm(`raster.rs`의 `SAME_DEPTH_MM`) 안인 면은 먼저 그린 면이 남습니다. 그림이 실행마다 달라지지 않게 하려는 것입니다.
- 히트맵의 공사비·탄소 눈금 끝은 95% 자리 값(값이 있는 요소가 20개 미만이면 최대값)이고, 그 값이 0이면 최대값을 씁니다. 빨강은 한도를 넘을 때만 씁니다.
- BCF 이슈의 시점만 있을 때는 목표점이 모델(모든 레벨의 요소와 링크 모델의 둘레 + 500 mm) 밖이거나 숫자가 아니면 상자를 넓히지 않고 알립니다.
- 간섭 BCF의 카메라는 간섭 상자 가운데를 봅니다. MCP 응답의 CSV 글에는 U+FEFF를 넣지 않고 파일에만 넣습니다.
- 참조 IFC의 매핑 원점은 `대상 × 원점` 순서로 곱해 읽고 그 수를 알립니다(buildingSMART IFC4 설명, IfcOpenShell, web-ifc와 같은 순서).

**AI와 배포**

- 앱 안의 AI 자동화는 Claude(`claude`), Codex(`codex`), Antigravity(`agy`) 세 CLI를 모두 씁니다. 자동 설계는 AI 없이 규칙으로 초안을 만들고, AI는 고칠 수 있는 문제가 남았을 때만 부릅니다.
- 웹 재패키징, 커밋, 푸시는 소유자가 정했을 때만 합니다. "재패키징, 커밋 푸시"는 `web/PlanBOM.html`을 다시 만들고 `main`에 커밋해 `origin/main`에 푸시하는 것입니다.

## 7. 지금 상태와 남은 일

지금 `main`은 Wave 7 점검 문제 93건을 다섯 단계로 고친 `2380cc4`(2027-01-02 배포) 위에 이 문서를 더한 상태입니다. 전체 시험(본체 1,454개와 명령줄 10개)과 NWD 33개가 통과하고 데스크톱·웹 빌드 경고는 0입니다. 1층과 3층 자동 설계는 품질 점수 100, 판정 조건부(모델 값으로 확인한 비율 1층 57%, 3층 60%)입니다.

남은 일(앞에서부터):

1. **50층 자동 설계의 배관 간섭 10곳.** 50층 기본 건물은 배관끼리 부딪치는 곳이 10곳(겹침 18.5 mm) 나와 판정이 미달입니다. 1층과 3층은 0곳입니다. 다시 보는 방법:

   ```powershell
   '{"levels":50}' | Set-Content -Encoding ascii $env:TEMP\planbom-b50.json
   .\target\release\bom_like_plan.exe --auto-bim $env:TEMP\planbom-b50.json --out $env:TEMP\planbom-b50
   $LASTEXITCODE
   Select-String -Path $env:TEMP\planbom-b50\bim-verification-report.md -Pattern '배관 vs 배관 3D 간섭'
   ```

   기대 결과(고치기 전, 약 8초): 종료 코드 `2`, 콘솔에 `판정 미달, 품질 점수 100.0`과 `심각 결함 10건 (CLASH_HARD_3D)`, `Select-String`은 `배관 vs 배관 3D 간섭 발생 (침투 깊이 18.5mm) (18.5mm / 기준: <= 10.0mm)` 10줄. 점수는 100인데 판정은 미달이라는 점에 주의하세요(5절 6번). 고친 뒤에는 간섭 0곳이어야 하고, 1층·3층 결과와 위의 대표 견적이 바뀌면 그 이유를 적습니다. 50층 채점 시간 시험(`many_runs_score_quickly`, 기준 1.5초)은 `cargo test --release many_runs -- --ignored`로 봅니다.
2. **전기 기준값 원문 대조.** 케이블 허용전류(XLPE 공사방법 E), 주위 온도·묶음 보정 계수(IEC 60364-5-52 B.52.12, B.52.14, B.52.17, 제조사 사본), 차단기 정격과 차단용량(프레임 기본값)을 원문과 대조합니다. 코드와 README에 `원문 대조 전`으로 적힌 곳입니다.
3. **소방 기준값 원문 대조.** NFPC 103 별표 1, NFTC 103 표 2.1.1.1, Hazen-Williams C=120(KS D 3507), FU·DFU(NYC PC 2022 해외 참고값)의 국내 적용을 원문과 대조합니다.
4. **전압강하 온도.** 지금 계수(35.6/30.8/17.8)는 20 °C 구리, 리액턴스 없는 약식이라 실제보다 작게 나옵니다. 케이블이 90 °C일 때는 계산값보다 약 28% 큽니다. 운전 온도 저항과 리액턴스를 넣어야 합니다.
5. **"크기 평가 안 됨" 이슈의 요소 연결.** `RISER_NOT_SIZED` 이슈를 열어도 배관이 선택되지 않습니다(간섭 이슈는 연결됨). 이슈에 요소 번호를 붙입니다.
6. **"단면 박스"와 "단면 상자" 용어.** 3D 오른쪽 클릭 메뉴(`src/view3d.rs`의 `단면 박스`, `단면 박스 맞춤`)와 패널·README(`단면 상자`)가 다릅니다. 한쪽으로 맞춥니다.
7. **아직 사람이 보지 않은 화면.** 브라우저의 영어 화면, 덕트 풍속 말고 다른 히트맵 6종, 단면 상자의 다른 손잡이와 [맞춤]·[선택 둘레]·[현재 레벨]·[끄기] 단추, Edge와 Firefox. 데스크톱 3D 단면 상자를 실제 창에서 마우스로 끌어 본 사람은 아직 없습니다. 3층 예제 도면의 종단면(소화배관 표기가 촘촘함)도 읽을 만한지 봐야 합니다.
8. 그 밖의 한계: 예전에 내보낸 IFC·BCF와는 요소 고유 번호가 이어지지 않습니다(새로 내보낸 파일로 이슈를 다시 만듦). 나머지는 README의 [알려진 한계](../README.md#알려진-한계)에 있습니다.

## 8. 저장소에 없는 것

- **소유자의 큰 NWD 2개**(`exist_3d_Model.nwd`, `new_3d_model.nwd`): 공개하지 않습니다. 필요하면 소유자에게 받아 `examples\`에 직접 복사합니다. `.gitignore`가 `examples/*.nwd`를 막습니다. 50만 요소를 넘는 큰 모델의 GPU 버퍼·속도 문제는 이 파일들로 찾았습니다.
- **공개 NWD 샘플 12개**: 저장소에 넣지 않고 `scripts\get-nwd-samples.ps1`로 받습니다.
- **시험용 그림 폴더** `shots/`: `--screenshot --demo`가 만드는 그림입니다. 다시 만들 수 있어 올리지 않습니다.
- **새 한국어 문장 해석기 시안**: 이번에는 쓰지 않기로 해서 저장소에 없습니다. 앱은 예전 해석기(`src/brief.rs`)를 쓰고, 그 오독 세 가지만 고쳤습니다.
- **`target\`**: 빌드 산출물입니다.
