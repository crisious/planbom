# PlanBOM Wave 7 점검 문제 수정 계획 (2026-12-28)

- 근거: Wave 7 배포본(`main` `13c05e2`) 실제 동작 점검 보고서와 그 근거 원본(`planbom-wave7-audit-raw.json`). 확인된 문제 93건(높음 32, 중간 47, 낮음 14).
- 결정: 오너가 다섯 단계를 순서대로 모두 고치기로 했다.
- 근거 번호 표기: `묶음 번호`는 원본의 `findings[index]`, `묶음 missed n`은 같은 묶음의 `missed[n]`(0부터)이다. 묶음은 `load-fire`, `electrical-openbim`, `viewer-docs`, `automation` 네 개다. 1단계 결과의 별도 검토(`stage1-review-raw.json`, 53건)는 `fire-tab n`, `kec-cobie n`, `documents n`, `outputs-tests n`으로 적는다.
- 모든 점검 문제(93건, `missed` 41건)와 1단계 검토 문제(53건)의 단계 배정은 [부록 A](#부록-a-점검-문제-전체-배정표)와 [부록 B](#부록-b-1단계-검토-53건-처리표)에 있다.

## 단계 요약

| 단계 | 목표 | 상태 |
| :---: | :--- | :--- |
| 1 | 사실과 다른 결과물 차단 | 배포 완료 (`2380cc4`, 2027-01-02 `origin/main` 푸시) |
| 2 | 자동 설계와 점수 바로잡기 | 배포 완료 (`2380cc4`, 2027-01-02 `origin/main` 푸시) |
| 3 | MCP와 AI CLI | 배포 완료 (`2380cc4`, 2027-01-02 `origin/main` 푸시) |
| 4 | 엔지니어링 계산 | 배포 완료 (`2380cc4`, 2027-01-02 `origin/main` 푸시) |
| 5 | 3D 화면과 COBie 참조·BCF | 배포 완료 (`2380cc4`, 2027-01-02 `origin/main` 푸시) |

## 1단계: 사실과 다른 결과물 차단

목표: 앱이 만드는 파일, 화면, MCP 응답이 측정하지 않은 값을 측정값으로, 가정값을 계산 결과로, 판정할 수 없는 것을 합격으로 보여 주지 않게 한다. 계산 방식 자체는 바꾸지 않는다.

근거(부록 A의 1단계 열과 같다. 단계별 근거 목록과 부록 A가 다르면 부록 A가 기준이다): `load-fire 0`, `1`, `2`, `3`, `6`, `8`, `9`, `13`, `16`, `19`, `missed 1`, `missed 2`(TAB 가짜 측정값, NFPC 판정과 급수압 0 처리, 헤드 1개 유량·직교 거리 가정 표기, 기계설비법 체크리스트, 오피스 가정, 위생기구 추정, 탄소 고정 질량), `electrical-openbim 0`, `1`, `4`, `8`, `14`, `23`, `missed 2`, `3`, `4`, `7`(KEC 가정값, 가상 분전반, SC_kA, 빠진 분전반 표기, COBie 지어낸 자산 정보, BCF·SLD 표기와 테스트), `viewer-docs 12`, `14`, `15`, `missed 0`, `1`, `2`, `4`, `5`(README 과장, 고정 생성일), `automation 0`, `2`, `3`, `5`, `8`, `11`, `13`, `14`, `15`, `18`, `19`, `21`, `22`, `23`, `24`, `missed 3`(README와 보고서 표기, 동작은 뒤 단계).

### 1단계 결과

| 항목 | 바꾼 내용 | 파일 |
| :--- | :--- | :--- |
| TAB 기록표 | 디퓨저·덕트·배관·대체 행 모두 1차측정값, 조정후측정값, 편차를 비우고 판정을 `미측정`으로 둔다. 비고는 `현장 기입용 양식 - 측정값 미기입`으로 시작하고 설계값 출처(모델 풍량, 300 CMH 가정, 단면적 x 가정 유속 5 m/s 또는 1.2 m/s, 간이 부하·가상존)를 적는다. 열 구성은 그대로다. | `src/hvacload.rs` |
| NFPC 103 판정 | `all_pass`를 없애고 `NfpcStatus`(`not_applicable`, `not_evaluable`, `preliminary`)로 바꿨다. 헤드 0개는 해당 없음, 소화배관 없음은 판정 불가, 계산되면 예비 계산이다. 처음에 둔 불합격(`fail`)은 검토(`fire-tab 0`, `1`)에 따라 없앴다: 가정한 급수압과 수원 위치로는 불합격도 낼 수 없다. 부족이 예상되면 `shortfall_expected`를 켜고 사유에 헤드 번호, 급수압(가정값/입력값), 수원 위치 가정, 높이차, 관경, 길이를 적은 뒤 실제 급수압과 수원 위치, 배관망 추적이 필요하다고 쓴다. 대표 헤드는 말단압이 가장 낮은 헤드이고 `critical_check`도 같은 헤드다. 수원은 가장 낮은 소화배관의 두 끝점 중 정해진 규칙(x, y가 작은 쪽)으로 골라 그린 방향과 무관하다. 프로젝트 응답에는 `meets_head_minimum`이 없다(`HeadPressureEstimate`). 급수압은 `Option`으로 받아, 생략하면 0.45 MPa를 가정값으로 표시하고 0 이하나 숫자가 아니면 판정 불가로 둔다. 결과에 급수압, 가정 여부, 관경(소화배관 평균), 가정 목록을 담는다. 단일 구간 함수의 `pass`는 `meets_head_minimum`으로 이름을 바꿨다. | `src/nfpc.rs` |
| 기계설비법 체크리스트 | `passed: bool`을 `MechLawCheckStatus`(`missing`, `needs_review`, `form_only`, `not_applicable`)로 바꿨다(검토 뒤 `fail` 삭제). 적합 상태는 없다. 열부하는 Room이 없으면 미작성, 있으면 확인 필요. 규격 적정성은 확인 필요(풍속·정압·양정 미계산). 소방은 NFPC 상태를 따른다. TAB 두 항목은 양식만 작성(미측정)이며, 물분배는 냉온수·급수 배관이 없으면 미작성이다. | `src/hvacload.rs` |
| KEC 분전반 | 행마다 부하·길이·차단용량의 출처를, 분전반마다 가상 여부와 간선 길이 출처를, 보고서에 가정 목록(역률·수용률·전압·상, 층마다 첫 분전반만 집계해 빠진 분전반 이름 포함)을 담는다. CSV 끝에 `PanelSource,LoadSource,LengthSource,SC_Source,PF_DF_V_Source` 열을 붙이고 `KEC_OK` 열은 `KEC_Check`(`OK_ASSUMED`/`NG_ASSUMED`)로 바꿨다. `all_kec_ok`는 `kec_status`(`not_applicable`, `ok_on_assumed_values`, `ng_on_assumed_values`)로, 차단기 JSON의 `kec_ok`는 `kec_ok_on_assumed_values`로 바꿨다. 단선결선도는 모든 kW(분전반 상자, 하단 표 포함)와 길이·kA에 `*`, 가상 분전반에 `[V]`, 판정에 `OK*`/`NG*`를 붙이고 하단에 ASCII 주석 두 줄을 넣는다. 분기 글자는 표시 전 길이를 넘지 않게 줄여 14개 분전반까지 겹치지 않는다(15개부터 겹침, 표시 전은 14개부터). 계산은 바꾸지 않았다. | `src/kecpanel.rs`, `src/pdfplot.rs` |
| COBie와 파일 시각 | Type의 Manufacturer, ModelNumber, ExpectedLife, WarrantyDurationUnit, Component의 SerialNumber, InstallationDate, BarCode, Space의 UsableHeight, NetArea, Facility의 SiteName을 `n/a`로 쓴다. CreatedOn은 호출자가 넘기고, 납품·PlanScript·MCP는 내보내는 시각(UTC, 끝에 `Z`)을 넘긴다. IFC·STEP `FILE_NAME`과 BCF `CreationDate`도 고정 날짜 대신 내보낸 시각(UTC `Z`)이다. 시계는 데스크톱 `SystemTime`, wasm `js_sys::Date::now()`로 읽는다. 빈 값이면 `n/a`다. MCP `export_cobie24`는 `created_on` 인자를 받는다. | `src/openbim.rs`, `src/platform.rs` |
| 납품 보고서와 다른 출력 | `bim-verification-report.md`의 엔지니어링 요약을 `engineering_summary_md`로 묶었다. 냉방부하 줄에 오피스로 계산한 실 수, KEC 줄에 가상 분전반과 가정값, NFPC 줄에 상태·급수압 가정·관경, TAB 줄에 양식임을 적고 `pass=`, `ok=`를 없앴다. PlanScript `TABCSV`, `KECPANEL`, `NFPC`, `COBIE`와 MCP `export_tab_report`, `evaluate_kec_panel`, `verify_nfpc103`, `export_cobie24`도 같은 상태와 가정값을 낸다. 점수 산식과 MCP 응답 포장 형식은 그대로다. | `src/autobim.rs`, `src/planscript.rs`, `src/mcp.rs` |
| 열부하 용도 | `infer_room_usage_known`이 이름에서 용도를 알 수 없으면 `None`을 돌려주고, 실 결과에 `usage_assumed_office`, `virtual_zone`, `virtual_zone_fixed_area`, 요약에 `office_assumed_rooms`, `virtual_zones`를 넣었다. 냉방부하 줄, PlanScript `HVACLOAD`, TAB 대체 행, 물분배 TAB 항목에 가상존 수와 면적(요소 없는 층은 100 m2 고정)을 적는다. 계산값은 그대로다. | `src/hvacload.rs` |
| IFC Pset | `Pset_PlanBOM_MEP`의 상수 유속(4.5/1.5/2.5 m/s), 압력손실(0.8/180 Pa/m), 헤드 유량 80, `SeismicZone`을 지우고 계통, 스풀 태그, 층 번호와 디퓨저 설계 풍량(`DesignAirFlowRate`, m3/s)만 쓴다. 다시 가져올 때는 `DesignAirFlowRate`를 CMH로 바꾸고, 예전 파일의 `FlowRate`(CMH)도 읽는다. | `src/openbim.rs` |
| 살수 범위 | 참/거짓 `sprinkler_coverage_ok`를 없애고 `sprinkler_coverage_status`(`not_applicable` 해당 없음, `not_covered` 미충족, `rough_check_no_gap_found` 간이 점검에서 빈 곳을 찾지 못함)로 바꿨다. 헤드나 점검 구역이 없으면 해당 없음, 미충족 격자점·헤드 부족·미점검 층이 있으면 미충족이다. `coverage_note`는 상태 이름으로 시작하고 `4.2 m 격자 중심점 간이 점검, NFPC 103 살수 계산 아님`과, 실을 점검했으면 `같은 층의 실(Room) 밖 면적(복도 등)은 점검하지 않음`을 붙인다. MCP `get_fab_spool_schedule`(`sprinkler_coverage_status`, `sprinkler_coverage_label`), CSV 요약 `살수점검=`, PlanScript `SPOOL`이 같은 문구를 쓴다. 계산은 그대로다(4단계). | `src/fabspool.rs`, `src/mcp.rs`, `src/planscript.rs` |
| 위생 Hunter | `SanitarySizingSummary`에 `basis`(`estimated_from_room_area`, `estimated_from_pipe_length`, `no_basis`, `given_units`)와 `basis_note`를 넣고, 근거가 없으면 관경을 `null`로 둔다. MCP `verify_nfpc103`와 PlanScript `HUNTER`가 추정값임을 적는다. | `src/nfpc.rs`, `src/planscript.rs` |
| 그 밖의 표기 | 적산 근거와 BOM 초안(CSV 출처 열, 근거, 요약, 초안 창 배지)의 `실측`을 `모델 산출`로, 보고서와 PlanScript `CARBON`의 탄소 값에 유형별 고정 질량 표기(디퓨저 포함)를, 보고서 TDH 줄에 가정 유속·35 kPa·35%를, ESP 줄에 말단/필터 70 Pa·국부손실계수 0.35·여유율 1.10 가정과 NC 간이식을, 트레이 줄에 트레이당 케이블 단면적 12000 mm2·63 A·1.15 ohm/km 가정과 모델에 케이블 정보가 없음을, 게이트 7 줄에 요소 개수만 비교·예산 미비교를, TAB 비고의 최소값 행에 `최소값 적용`을 적었다. `TRAY_*` 결함의 측정값에 가정 기준을 붙였다. NFPC 응답의 `schedule_violations`는 `schedule_suspects`(`heads_at_or_beyond_pipe`, `dn_if_all_counted_heads_fed`)로, `design_simultaneous_heads`는 `assumed_simultaneous_heads`로 바꾸고 가정 목록에 거리로 센 헤드 수와 동시개방 가정을 넣었다. KEC 차단기 JSON의 `protection_coord_ok`는 `protection_coord_ok_on_assumed_values`로 내보낸다. 점수 산식은 그대로다. | `src/kestimate.rs`, `src/aibom.rs`, `src/hvacload.rs`, `src/bimcheck.rs`, `src/airflow.rs`, `src/autobim.rs`, `src/nfpc.rs`, `src/kecpanel.rs` |
| IFC 가져오기·단위·작성일 | 풍량이 없는 디퓨저를 300 CMH가 아니라 0으로 가져온다(TAB은 `모델에 풍량이 없어 300 CMH 가정`, 다시 내보내면 풍량 없음). COBie는 풍량이 없는 디퓨저에 `DesignFlow` 행을 쓰지 않는다. `IfcOwnerHistory.CreationDate`는 0(1970-01-01) 대신 내보낸 시각이고 시계가 없으면 owner history를 뺀다. `Qto_*` 길이는 파일이 선언한 mm로 쓴다(면적 m2, 부피 m3는 선언과 같았음, 다시 읽는 코드는 없음). | `src/openbim.rs` |
| README 4개 언어 | Wave 4~7 설명을 지금 동작에 맞추고 `알려진 한계`(영어 Known Limitations, 일본어 既知の制限, 중국어 已知限制)를 두었다. AI 기능별 CLI 사용 범위(스튜디오·`--auto-bim`만 미사용), 프리셋, A등급의 뜻, 샌드박스 인자, 열부하 방식, TAB 양식, KEC 가정값, NFPC 상태, COBie 8개 시트와 `n/a`, 단면 상자·히트맵 한계, MCP 한계를 네 언어에 같은 내용으로 적었다. | `README*.md` |

실행 확인(2026-12-28):

- `cargo test`: 221 passed, 0 failed, 18 ignored, 경고 0건. 새 테스트 11개를 더했다(이전 210개). 재검토 보완(부록 C) 뒤에는 236 passed, 0 failed, 19 ignored, 경고 0건이다.
- NWD 12종(`NWD_FILES=nwd-samples\files-downloaded-12.txt`, `nwd::` ignored 테스트): 17 passed, 0 failed.
- `cargo build --release`: 경고 0건. `cargo check --target wasm32-unknown-unknown`: 경고 0건.
- 새 release 실행 파일로 기본 brief(`{}`)를 `--auto-bim`으로 돌린 결과(임시 폴더, 확인 후 삭제):
  - `tab-balancing-sheet.csv`: `공급 공기,T-32,1층,RM-S1,풍량,CMH,550.0,,,,미측정,현장 기입용 양식 - 측정값 미기입; 설계값=모델의 디퓨저 풍량`
  - `panel-schedule.csv`(1단계 보완 뒤): `EP-L101,...,3.22,5.00,OK_ASSUMED,MODEL,ASSUMED_FIXED_2400W_NO_OUTLETS_IN_MODEL,ASSUMED_FIXED_22M,DEFAULT_BY_AF,ASSUMED_BY_CATEGORY`
  - `bim-verification-report.md`: `- NFPC 103 Sprinkler: 판정 불가 - 헤드 12개, 소화배관 0본, 급수압 0.45 MPa (가정값) - 소화배관(PipeSys::Fire)이 없어 헤드까지의 수리계산을 할 수 없음`, `- Total Cooling Load: 43.1 kW (간이 W/m2 추정, 실 6개 중 6개는 실 용도를 알 수 없어 오피스로 계산)`
  - `cobie-2.4.json`: Type `"Manufacturer": "n/a"`, Component `"SerialNumber": "n/a"`, `"InstallationDate": "n/a"`, `"CreatedOn": "2026-12-28T06:42:42Z"`(UTC 내보내기 시각, 1단계 보완 뒤)

1단계에서 남긴 것과 새로 확인한 것:

- 납품 패키지는 이제 COBie 생성일 때문에 실행마다 `cobie-2.4.json`이 달라진다. 같은 brief의 결과를 바이트 단위로 비교하는 점검은 이 파일을 빼야 한다.
- 기본 brief의 점수는 여전히 100.0 (A)이고 종료 코드는 0이다. NFPC 판정 불가가 점수에 반영되지 않는 문제는 2단계(`load-fire missed 7`, `automation 4`)다.
- `panel-schedule.csv`의 MAIN 행 DemandFactor `1.00`은 그대로다(`electrical-openbim missed 9`, 4단계).
- 단선결선도에서 한글 층 이름이 빠져 `(1)`처럼 보이는 문제는 그대로다(`electrical-openbim 24`, 5단계).
- TAB CSV는 여전히 BOM 없는 UTF-8이다(`load-fire missed 10`).
- 처음 보고에서는 테스트를 옛 코드에 대해 실행하지 않았다. 검토 보완에서는 저장소를 임시 폴더로 복사해 동작 38가지를 하나씩 되돌리고 테스트가 실패하는지 확인했다. 그러나 재검토에서 IFC 가져오기의 `FlowRate`·`SpoolTag` 경로는 되돌려도 테스트가 통과했다(`code-output 4`). 재검토 보완에서는 이 경로에 테스트를 따로 두고 되돌려 실패를 확인했다([부록 C](#부록-c-1단계-재검토-24건-처리표)).

## 2단계: 자동 설계와 점수

목표: `--auto-bim`이 brief를 실제로 반영하고, 점수가 법규·예산 결과와 어긋나지 않게 한다. 이 단계 뒤에는 점수가 내려갈 수 있다.

작업 지시서: [2026-12-28-wave7-stage2-work-order.md](./2026-12-28-wave7-stage2-work-order.md)(A부 모델 생성, B부 입력과 점수). A부만 끝낸 상태로는 배포하지 않는다.

1단계 재검토에서 넘긴 것: `documents 0`(README 프리셋 문장: Plant/Cleanroom·Remodel 글은 프리셋 전체를 불러오고, 층고는 늘 열린 프로젝트의 층에서 오며, `--auto-bim`은 `preset` 키를 무시함. 프리셋 반영 동작을 B부에서 바꾸므로 그때 함께 고침), `documents 8`(README 트레이 문장: 보정은 100 mm 미만 높이와 충전율 45% 초과 트레이의 크기를 바꾸고, 누적 135 m를 넘게 하는 트레이만 지우고 뒤의 짧은 트레이는 남김. 트레이 보정을 B부에서 바꾸므로 그때 함께 고침), `documents 3`의 예산 비교와 점수(보고서에는 1단계 재검토에서 `예산 미비교`만 적음).

근거: `automation 2`(트레이 삭제), `3`(예산 미반영), `4`(KEC·NFPC가 점수에 미반영), `9`(CFM 단위), `10`(brief 파싱 실패를 기본 오피스로), `11`(밑그림·참조 입력 미사용), `12`(층고 무시), `13`(스튜디오 프리셋), `14`(N+1 프리셋), `16`, `17`(빈 모델 100점), `18`, `25`, `26`, `load-fire 1`의 소화배관 생성, `load-fire 21`(CFM), `load-fire missed 4`(복도 누락), `missed 6`(층고), `missed 7`(NFPC 결과가 등급에 무관), `electrical-openbim 10`, `automation missed 0`(기기마다 원점부터 따로 배관), `1`(냉온수 배관에 헤드·디퓨저 연결), `2`(다층 brief에 공조기 없음), `3`(냉방부하 오피스 값), `4`(계산 풍량 미반영), `5`(자연어 실 격자가 건물 크기를 덮음), `6`(간격·복도 값 해석), `7`(층수·층고·예산·이름 미해석), `8`(기존 모델 위에 새 층). 1단계 검토에서 넘긴 것: `documents 3`, `4`, `5`, `6`(README에 한계로 적음).

A부 진행 상태(2026-12-28, 작업 트리에만 있음): 층 배치(`src/floorplan.rs` 신규), 나무 경로(`src/autoroute.rs`의 `plan_tree`와 층별 `route_level_*`), 입상 스텁, 파이프라인, 게이트 2·3 최소 수정, PlanScript·MCP 명령을 지시서대로 바꿨다. 그때 `cargo test`는 260 passed, 0 failed, 19 ignored, 경고 0건이었고 A8 수량 표 5종, 80x50 m, 3층이 지시서 값과 같았다(소화배관 수에는 입상 스텁을 넣지 않는다). 이 숫자는 그 뒤 바뀌었다: A부 보완 뒤 296 passed, 19 ignored, A부 보완 2차 뒤(2026-12-29) 344 passed, 0 failed, 20 ignored다. 수량도 연결 판정, 비워 둘 자리(AHU와 분전반 위, 입상 자리, 기둥), 트레이 전압강하 계산을 고치며 바뀌어 지시서 값과 더는 같지 않다(예: 사무실 덕트 24개 69.30 m -> 28개 102.98 m, DataCenter 트레이 112개 -> 155개 251.43 m, 80x50 m 덕트 726.0 m). 바뀐 까닭은 작업 보고서 `stage2a-fix-report.md`와 `stage2a-fix2-report.md`에 있다. 옛 채점기는 7개 실행 모두 100.0점을 주므로 B부 없이 배포하지 않는다.

A부 검토 보완(2026-12-28, 작업 트리에만 있음): 검토 지적 가운데 A부 항목(연결성 판정, 경로와 기존 배관, 덕트 높이, 기계실, 트레이 전압강하, 태그, 게이트 5·6 요약, 가정과 제외 절, 견적 슬리브와 내진 버팀대, PDF 실 이름, COBie 설명, 스튜디오 기록, 시험 공백 일부)을 고쳤다. 처리와 남은 시험 공백은 작업 보고서 `stage2a-fix-report.md`에 있다. B부로 넘긴 것:

- 실패한 실행의 보고서 머리글이 PASS로 나오는 문제(`outputs-2`, `checks-8`, `deliverables-0`).
- CLI가 잘못된 brief를 버리고 기본값으로 실행하는 문제(`outputs-11`, `tests-1`).
- MCP `run_autonomous_bim`이 `cfm_per_terminal`을 버리는 문제(`checks-10`, `tests-0`).
- README(`deliverables-13`, `manual-17`, 77행과 100행 포함).

B부 진행 상태(2026-12-30, 2zd). 14개 채점 항목과 실측·가정 구분, 자동 설계 이력과 새 파일 저장, 층별 실행 조건을 적용했다. 초기의 냉온수·배수 입상 겹침은 이후 경로와 입상 접속점 처리로 보완했다. 수평 스텁과 층간 입상은 별도이며 두 연결점의 작은 쪽 단면을 쓴다. 층내 수직 연결의 보온·외장·배관 도장을 포함한다. 벽 관통부는 같은 층·벽·계통에서 평면 거리와 높이 틈이 각각 50 mm 이내인 경우에만 합친다. 표식·견적·평가는 같은 개구부 수를 쓴다. 수정한 표식과 구형 표식을 보존한다.

후속 범위는 3단계의 명령 입력 검증과 열린 창의 MCP 편집·파일 교체, 4단계의 방화댐퍼·배관 외경과 제작 단위 상세, 5단계의 COBie·BCF·외부 IFC 포트망과 PDF 한글이다. 자체 IFC4의 계통·장비·실·관통 표식 왕복은 2단계에서 확인한다. 위 기록의 시험 수와 예시 수량은 당시 결과다.

## 3단계: MCP와 AI CLI

목표: MCP 응답 형식과 앱 반영을 바로잡고 AI CLI 감지를 연결한다.

근거: `automation 0`(content 배열 누락), `1`(PlanScript 결과 미표시), `5`(`available_clis`가 항상 비어 있음), `6`(GUI 브리지에서 수정이 버려짐), `7`(`export_dxf` 빈 파일), `19`, `21`, `22`(샌드박스 허용 목록의 없는 도구 이름), `23`(읽기 전용 샌드박스의 `export_step` 쓰기), `24`(`--mcp-sandbox` 인자), `load-fire 22`, `electrical-openbim 14`, `viewer-docs missed 0`, `1`, `2`, `automation missed 9`(`--mcp-standalone` 단독 실행), `automation missed 10`(`run_engineering_checks`가 개수만 반환). 1단계 검토에서 넘긴 것: `documents 10`, `11`(README에 한계로 적음).

## 4단계: 엔지니어링 계산

목표: 소방 배관망 추적, 표 값 교정, 용도별 부하, 분전반별 집계를 실제 계산으로 바꾼다. 1단계에서 붙인 가정 표시는 계산이 모델 값으로 바뀐 항목부터 걷어 낸다(예: NFPC가 배관망을 추적하면 `preliminary` 대신 합격을 낼 수 있게 상태를 넓힌다).

2단계 A부 검토에서 넘긴 것: TAB 설계값이 모델 유량과 다른 문제, 스풀별 이음쇠 수가 층 전체 합계로 나오는 문제(`deliverables-11`), 헤드 수별 관경표를 NFPC 103 별표 1 원문과 대조하는 일(코드는 65A 20개, 80A 40개, 100A 80개, 125A 120개).

A부 보완 2차 검토에서 넘긴 것: 20~40 mm 어긋난 헤드와 디퓨저의 줄 맞춤(2차 검토 `commands-19`).

2단계 B부에서 넘긴 것: 내진 버팀대는 배관 구간마다 최소 1개를 두는 지금 규칙을 유지했다. 배관 구경과 구간 길이에 따른 예외(작은 구경이나 짧은 구간을 빼는지)는 이 단계에서 기준 원문과 대조해 정한다. KEC 항목이 층마다 첫 분전반만 보므로 80 x 50 m 오피스는 분전반 EP-101 하나(간선 120 m, 최대 전압강하 4.64%)에 모든 부하가 붙어 KEC 점수가 0이 되는 문제(`documents 7`과 같은 원인).

근거: `load-fire 2`, `3`, `4`, `5`, `7`(소방 수리), `9`(용도 미상 실을 오피스로), `10`, `11`, `12`(부하), `13`(TAB 설계값을 airflow 결과로), `14`, `15`, `16`, `17`(Hunter), `18`, `19`, `20`(탄소), `23`, `load-fire missed 0`(CMH 불일치), `1`(최불리 헤드), `3`(Room 없는 층), `5`(헤드 간격·유속), `8`(기준개수), `9`(TAB 장비 행), `11`(설계 온도차), `electrical-openbim 1`, `5`, `6`, `11`, `17`, `22`, `electrical-openbim missed 0`(간선 < 분기), `5`(고압 수전), `8`(100 m 가산), `9`(MAIN 수용률 표기). 1단계 검토에서 넘긴 것: NFPC 합격/불합격 판정(`fire-tab 0`, 배관망 추적 뒤 상태를 넓힘), 살수 범위 계산(`fire-tab 4`), Hunter 위생기구 요소(`fire-tab 5`), 가상존 100 m2(`fire-tab 6`), 양정 유량·장비 손실(`documents 9`, 새 문제), 분전반별 집계(`documents 7`).

## 5단계: 3D 화면과 COBie 참조·BCF

목표: 단면 상자 범위 조절과 실제 절단, 해석값 기반 히트맵, COBie 참조와 Contact 시트, BCF 가져오기 화면.

근거: `viewer-docs 0`~`11`, `13`, `16`, `viewer-docs missed 3`, `4`, `5 (a)(b)`, `6`, `7`, `electrical-openbim 2`, `3`, `4`, `7`, `9`, `12`, `13`, `15`, `16`, `18`, `19`, `20`, `21`, `23`, `24`, `electrical-openbim missed 1`(장비 태그), `4`(SLD 겹침, 1단계 보완에서 표시 전보다 나쁘지 않게만 함), `6`(ZIP 이름), `7`(BCF 날짜·FOV, 날짜는 1단계 보완에서 실제 시각으로 바꿈), `automation 20`(납품 BCF 이슈에 요소 없음, 69바이트 스냅샷), `load-fire missed 10`(TAB CSV BOM). 1단계 검토에서 넘긴 것: IFC 가져오기의 계통·장비 종류·포트·실 복원(`documents 2`, 새 문제).

2단계 A부 검토에서 넘긴 것: PDF 도면(`deliverables-2`, `3`, `8`, `9`, `10`, `11`, `17`, `18`). 입상 계통도가 고정 그림인 문제, 기계실 확대 상세도가 용지를 벗어나는 문제, 덕트 BOP가 중심 높이로 적히는 문제, 축척 표기와 막대, 잘린 수량표다.

A부 보완 2차 검토에서 넘긴 것: STEP 내보내기에 문, 디퓨저, 헤드, 조명이 없는 문제(2차 검토 `deliverables-10`), IFC 글자 표기(2차 검토 `deliverables-11`).

## 단계 사이의 약속

- 1단계의 상태 enum(`NfpcStatus`, `MechLawCheckStatus`)과 출처 열(`*Source`)은 뒤 단계가 값을 모델에서 읽게 되면 그 항목만 바꾼다. 출력 이름은 유지한다.
- `evaluate_project_nfpc103`의 `Option<f32>` 급수압은 2단계에서 brief가 급수압을 줄 때 그대로 넘긴다.
- COBie `created_on` 인자는 5단계의 Contact 시트 작업에서도 유지한다.

## 부록 A: 점검 문제 전체 배정표

점검 보고서의 문제 93건(`findings`)과 놓친 문제 41건(`missed`, 표에서 `m`)을 모두 단계에 배정했다. 한 문제가 두 단계에 있으면, 1단계에서 출력과 README가 사실대로 말하게 하고 동작은 뒤 단계에서 고친다는 뜻이다. 계획에 넣지 않은 문제는 없다.

| 묶음 (findings+missed) | 1단계 | 2단계 | 3단계 | 4단계 | 5단계 |
| :--- | :--- | :--- | :--- | :--- | :--- |
| `load-fire` (24+12) | 0, 1, 2, 3, 6, 8, 9, 13, 16, 19, m1, m2 | 1, 21, m4, m6, m7 | 22 | 2, 3, 4, 5, 7, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 23, m0, m1, m3, m5, m8, m9, m11 | m10 |
| `electrical-openbim` (25+10) | 0, 1, 4, 8, 14, 23, m2, m3, m4, m7 | 10 | 14 | 1, 5, 6, 11, 17, 22, m0, m5, m8, m9 | 2, 3, 4, 7, 9, 12, 13, 15, 16, 18, 19, 20, 21, 23, 24, m1, m4, m6, m7 |
| `viewer-docs` (17+8) | 12, 14, 15, m0, m1, m2, m4, m5 | - | m0, m1, m2 | - | 0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 16, m3, m4, m5, m6, m7 |
| `automation` (27+11) | 0, 2, 3, 5, 8, 11, 13, 14, 15, 18, 19, 21, 22, 23, 24, m3 | 2, 3, 4, 9, 10, 11, 12, 13, 14, 16, 17, 18, 25, 26, m0, m1, m2, m3, m4, m5, m6, m7, m8 | 0, 1, 5, 6, 7, 19, 21, 22, 23, 24, m9, m10 | - | 20 |

## 부록 B: 1단계 검토 53건 처리표

| 번호 | 처리 | 위치 | 남은 단계 |
| :--- | :--- | :--- | :---: |
| `fire-tab 0` | 불합격 상태 삭제, 부족 예상은 예비 계산으로 두고 사유에 헤드·가정·필요 정보를 적음, 체크리스트도 같음 | `src/nfpc.rs`, `src/hvacload.rs` | 4 |
| `fire-tab 1` | 불합격 규칙 삭제, 수원 끝점을 그린 방향과 무관하게 고름 | `src/nfpc.rs` | 4 |
| `fire-tab 2` | PlanScript `HVACLOAD`에 간이 추정, 오피스 가정 수, 가상존 수와 면적 | `src/planscript.rs`, `src/hvacload.rs` | - |
| `fire-tab 3` | 대표 헤드 = 말단압 최저, `critical_check`도 같은 헤드, `meets_head_minimum` 없음 | `src/nfpc.rs` | - |
| `fire-tab 4` | 점검 없음·일부 층 미점검·헤드 부족이면 `sprinkler_coverage_ok=false`, 사유 표기 | `src/fabspool.rs`, `src/mcp.rs` | 4 |
| `fire-tab 5` | `basis`, `basis_note`, 근거 없으면 관경 없음 | `src/nfpc.rs`, `src/planscript.rs`, `src/mcp.rs` | 4 |
| `fire-tab 6` | 냉방부하 줄, TAB 대체 행, 물분배 항목에 가상존 면적(100 m2 고정) | `src/hvacload.rs`, `src/autobim.rs` | 4 |
| `fire-tab 7` | 최소값 행에 `최소값 적용`과 원래 값 | `src/hvacload.rs` | - |
| `kec-cobie 0` | IFC Pset 상수 삭제, 디퓨저 풍량만 m3/s로 | `src/openbim.rs` | - |
| `kec-cobie 1` | `kec_status`, 빈 모델은 `not_applicable` | `src/kecpanel.rs` | - |
| `kec-cobie 2` | 분전반 상자·하단 표 kW에 `*` | `src/pdfplot.rs` | - |
| `kec-cobie 3` | 분기 글자를 표시 전 길이 이하로, 14개까지 겹침 없음 | `src/pdfplot.rs` | 5 |
| `kec-cobie 4` | IFC·STEP·BCF 시각을 내보낸 시각으로 | `src/openbim.rs`, `src/stepout.rs` | - |
| `kec-cobie 5` | BarCode `n/a` | `src/openbim.rs` | - |
| `kec-cobie 6` | UsableHeight, NetArea `n/a` | `src/openbim.rs` | - |
| `kec-cobie 7` | 가정 목록에 역률·수용률·전압·상, CSV `PF_DF_V_Source` | `src/kecpanel.rs` | - |
| `kec-cobie 8` | `KECPANEL`이 가정 내용을 직접 출력 | `src/planscript.rs` | - |
| `kec-cobie 9` | UTC 시각 끝에 `Z`, MCP 설명 | `src/openbim.rs`, `src/mcp.rs` | - |
| `documents 0` | AI 자동화 창·코파일럿·BOM 초안은 CLI 실행, 스튜디오·`--auto-bim`만 미사용 | `README*.md` 30, 92행 | 3 |
| `documents 1` | IFC Pset 코드 수정, README 78행에 Pset 내용 | `src/openbim.rs`, `README*.md` | - |
| `documents 2` | 내보내기만 한다고 적고, 가져오기 한계를 적음 | `README*.md` 78행, 한계 | 5 |
| `documents 3` | `ref_obstacles`만 쓰고 링크·밑그림은 무시됨 | `README*.md` 70행, 한계 | 2 |
| `documents 4` | 누적 135 m 넘는 트레이 삭제 | `README*.md` 71행, 한계 | 2 |
| `documents 5` | 스튜디오는 평면 크기·실 격자만 반영, Wave 6 계획도 정정 | `README*.md` 79행, 한계, `docs/plans/2026-12-28-wave6-roadmap-and-development-plan.md` | 2 |
| `documents 6` | 예산 미비교, IFC 점검은 개수만 | `README*.md` 62행, 한계 | 2 |
| `documents 7` | 층마다 첫 분전반만 집계, 빠진 분전반을 가정 목록에 | `README*.md` 한계, `src/kecpanel.rs` | 4 |
| `documents 8` | 위생기구 추정 근거 | `README*.md` 85행 | 4 |
| `documents 9` | 양정 가정과 보고서 TDH 줄 표기 | `README*.md` 77행, 한계, `src/bimcheck.rs` | 4 |
| `documents 10` | 격리 표현 삭제, `export_step` 쓰기 경고 | `README*.md` 64행, 한계 | 3 |
| `documents 11` | `content` 배열 없는 15종, 빈 BCF, BCF 가져오기는 MCP만 | `README*.md` 86행, 한계 | 3, 5 |
| `documents 12` | 부록 A로 93건과 `missed` 41건 전부 배정 | 이 문서 | - |
| `documents 13` | 직교 거리(dx+dy+dz) x 1.2 | `README*.md` 한계 | 4 |
| `documents 14` | 네 상태, 소방 항목은 NFPC 결과를 따름 | `README*.md` 한계 | - |
| `documents 15` | 히트맵 5종 모두 근사값, 탄소는 고정 질량 | `README*.md` 83, 87행 | 5 |
| `documents 16` | 판정 칸 `미측정`, 보고서 TAB 줄도 같음 | `README*.md` 83행, `src/autobim.rs` | - |
| `documents 17` | 한국어 문장 정정, 막힌 도구 이름을 네 언어에 | `README*.md` 한계 | 3 |
| `documents 18` | 영어 77행을 예비 추정·간이 평가로 | `README.en.md` | - |
| `outputs-tests 0` | `kec-cobie 0`과 같음 | `src/openbim.rs` | - |
| `outputs-tests 1` | `kec-cobie 1`과 CSV `KEC_Check` | `src/kecpanel.rs` | - |
| `outputs-tests 2` | `fire-tab 4`와 같음, CSV 요약 표기 | `src/fabspool.rs` | 4 |
| `outputs-tests 3` | `fire-tab 5`와 같음 | `src/nfpc.rs` | 4 |
| `outputs-tests 4` | `fire-tab 0`과 같음 | `src/nfpc.rs` | 4 |
| `outputs-tests 5` | `kec-cobie 5`, `6`과 같음 | `src/openbim.rs` | - |
| `outputs-tests 6` | `kec-cobie 4`와 같음 | `src/openbim.rs`, `src/stepout.rs` | - |
| `outputs-tests 7` | 상자 글자·표 행에 `[V]`가 있는지 검사 | `src/pdfplot.rs` 테스트 | - |
| `outputs-tests 8` | 보고서와 `KECPANEL`의 가상 분전반 문구 검사 | `src/autobim.rs`, `src/planscript.rs` 테스트 | - |
| `outputs-tests 9` | 납품·MCP의 COBie 생성일이 실행 시각 범위 안인지 검사 | `src/autobim.rs`, `src/mcp.rs` 테스트 | - |
| `outputs-tests 10` | SLD kW 표기, 조명·간선 출처 열 검사 | `src/pdfplot.rs`, `src/kecpanel.rs` 테스트 | - |
| `outputs-tests 11` | `kec-cobie 2`와 같음 | `src/pdfplot.rs` | - |
| `outputs-tests 12` | 보고서 탄소 줄과 PlanScript `CARBON`에 근거 | `src/autobim.rs`, `src/planscript.rs`, `src/hvacload.rs` | 4 |
| `outputs-tests 13` | `fire-tab 2`와 같음, MCP 설명도 | `src/planscript.rs`, `src/mcp.rs` | - |
| `outputs-tests 14` | `kec-cobie 9`와 같음 | `src/openbim.rs` | - |
| `outputs-tests 15` | `실측`을 `모델 산출`로 | `src/kestimate.rs` | - |

## 부록 C: 1단계 재검토 24건 처리표

`되돌려 확인`은 저장소를 임시 폴더로 복사해 그 동작만 옛 코드로 되돌리고 `cargo test`를 돌렸을 때 실패한 테스트다(29가지 되돌림 모두 실패 확인). `-`는 문서만 고친 항목이라 테스트가 없다.

| 번호 | 처리 | 위치 | 되돌려 확인 |
|---|---|---|---|
| `code-output 0` | `sprinkler_coverage_ok` 참/거짓을 `SprinklerCoverageStatus`(`not_applicable`, `not_covered`, `rough_check_no_gap_found`)로 바꿈. 헤드나 실이 없으면 해당 없음, Room 밖 면적은 점검하지 않았다고 적음. MCP, CSV, PlanScript `SPOOL`이 같은 말을 씀 | `src/fabspool.rs`, `src/mcp.rs`, `src/planscript.rs` | `coverage_status_is_never_a_pass`, `detects_fire_damper_sprinkler_and_seismic_braces`, `wave5_mcp_tools_and_sandbox_isolation`, `wave7_outputs_say_what_was_assumed` |
| `code-output 1` | 게이트 4 요약에 ESP 가정(말단/필터 70 Pa, 0.35, 1.10), 게이트 6 요약과 `TRAY_*` 측정값에 케이블 단면적 12000 mm2, 63 A, 1.15 ohm/km 가정과 케이블 정보 없음 | `src/bimcheck.rs`, `src/airflow.rs` | `delivery_report_states_assumptions_and_issues_no_pass`, `defective_project_loses_points_and_reports_hints` |
| `code-output 2` | `schedule_violations`를 `schedule_suspects`(`heads_at_or_beyond_pipe`, `dn_if_all_counted_heads_fed`)로, `design_simultaneous_heads`를 `assumed_simultaneous_heads`로. 가정 목록에 거리로 센 헤드 수와 동시개방 가정 | `src/nfpc.rs`, `src/mcp.rs` | `schedule_suspects_say_heads_were_counted_by_distance`, `wave7_mcp_33_tools_and_calls` |
| `code-output 3` | IFC에 풍량이 없는 디퓨저를 0으로 읽음 | `src/openbim.rs` | `terminal_without_airflow_stays_without_airflow_through_ifc` |
| `code-output 4` | 예전 `FlowRate`, `SpoolTag` 복원에 각각 테스트를 둠 | `src/openbim.rs` 테스트 | `old_ifc_flow_rate_is_read_as_cmh`, `spool_tag_is_restored_as_the_mark`, `ifc4_topology_ports_and_pset_roundtrip` |
| `code-output 5` | SLD kA와 간선 길이의 가정 표시(`*`), MCP 살수 상태에 테스트 | `src/pdfplot.rs`, `src/mcp.rs` | `ext_pdf_sld_sheet_preserves_pdf_integrity`, `wave5_mcp_tools_and_sandbox_isolation` |
| `code-output 6` | KEC 차단기 JSON을 `protection_coord_ok_on_assumed_values`로 | `src/kecpanel.rs` | `schedule_marks_virtual_panels_and_assumed_values` |
| `code-output 7` | `IfcOwnerHistory.CreationDate`를 내보낸 시각으로, 시계가 없으면 owner history를 뺌 | `src/openbim.rs` | `export_time_stamps_are_the_real_utc_time` |
| `code-output 8` | 풍량이 없는 디퓨저에 COBie `DesignFlow` 행을 쓰지 않음 | `src/openbim.rs` | `cobie_has_no_invented_asset_data` |
| `code-output 9` | BOM 초안 CSV 출처 열, 근거, 요약의 `실측`을 `모델 산출`로. `src` 전체에서 다시 찾음 | `src/aibom.rs`, `src/panels.rs`, `src/ribbon.rs` | `csv_and_saved_draft` |
| `code-output 10` | `Qto_*` 길이를 파일이 선언한 mm로(면적 m2, 부피 m3는 선언과 같았음, 다시 읽는 코드 없음) | `src/openbim.rs` | `ifc_quantities_use_the_declared_project_units` |
| `documents 0` | B부에서 프리셋 반영이 바뀌므로 2단계 항목으로 넘김 | 이 문서 2단계 | - |
| `documents 1` | 영어, 일본어, 중국어 README 38행의 왕복 변환 문구를 내보내기로 고침 | `README*.md` | - |
| `documents 2` | IFC 가져오기가 화면과 MCP 도구 목록에 없고 BCF `snapshot.png`가 1x1 자리표시 그림이라고 적음 | `README*.md` | - |
| `documents 3` | 보고서 게이트 7 줄에 `예산 미비교`와 `요소 개수만 비교`. 비교와 점수는 B부 | `src/bimcheck.rs` | `delivery_report_states_assumptions_and_issues_no_pass` |
| `documents 4` | 1단계 실행 확인을 보완 뒤 출력으로 바꿈 | 이 문서 1단계 | - |
| `documents 5` | Wave 7 로드맵의 `전항목 True`에 정정 메모 | `docs/plans/2026-12-28-wave7-roadmap-and-development-plan.md` | - |
| `documents 6` | 부록 A와 단계별 근거를 맞춤(`load-fire 9`를 4단계 근거에) | 이 문서 | - |
| `documents 7` | 탄소 히트맵 근거 두 줄을 같게, 디퓨저 포함 | `README*.md`, `src/hvacload.rs` | `wave7_outputs_say_what_was_assumed` |
| `documents 8` | B부에서 트레이 보정이 바뀌므로 2단계 항목으로 넘김(A부에서 트레이 보정 자체를 지움) | 이 문서 2단계 | - |
| `documents 9` | 빠진 분전반 이름이 MCP 응답에만 있다고 고침 | `README*.md` | - |
| `documents 10` | 체크리스트 상태 이름을 실제 출력 값(`needs_review`, `form_only`, `missing`, `not_applicable`)으로 | `README*.md` | - |
| `documents 11` | `code-output 3`과 같음 | `src/openbim.rs` | `terminal_without_airflow_stays_without_airflow_through_ifc` |
| `documents 12` | `code-output 9`와 같음 | `src/aibom.rs` | `csv_and_saved_draft` |
