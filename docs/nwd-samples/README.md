# NWD 샘플 리소스 및 PlanBOM 종합 검증 결과 (14종)

PlanBOM(`planbom`, `bom_like_plan`)의 NWD/NWC 파서·변환·물량·간섭 검토 기능 실증을 위한 공개 샘플 12종 + 로컬 대형 샘플 2종(총 14종) 및 테스트 결과입니다.

- 로컬 `Program Files\Autodesk` 설치 샘플: **없음**
- 상세 메타데이터: [manifest.json](./manifest.json)
- `nwd::check` 원본 로그(`check-12.log`)와 `NWD_FILES` 목록(`files-downloaded-12.txt`, `files-all-14.txt`)은 저장소에 넣지 않았습니다. `.nwd` 파일도 넣지 않습니다. 공개 샘플 12개와 BOM 없는 목록 `nwd-samples/files-downloaded-12.txt`는 [`scripts/get-nwd-samples.ps1`](../../scripts/get-nwd-samples.ps1)이 만듭니다([../DEVELOPMENT.md](../DEVELOPMENT.md#33-nwd-실파일-시험-공개-샘플-12개) 참고).
- 원인 분석 보고서: [nwdle-records-rca.md](./nwdle-records-rca.md)
- 개발 명세 및 계획서: [2026-12-26-nwd-compatibility-and-test-plan.md](../plans/2026-12-26-nwd-compatibility-and-test-plan.md)

## 전체 14종 테스트 매트릭스

> 아래 표는 **2026-12-26, 파서 보강(`d93055a`) 전**에 잰 값입니다. 그 뒤 `src/nwd/geom.rs`를 고쳐 `nwdle` 8종도 지오메트리를 읽습니다. 지금 값은 [아래](#현재-값-2027-01-02-공개-12종) 표를 보세요.

| 파일명 | 크기 (B) | 버전 | 단위 | 노드 | 메시 | 삼각형 | 요소(elem) | BOM 행 | 중복(쌍둥이) | 결과 / 특이사항 |
| :--- | ---: | ---: | :--- | ---: | ---: | ---: | ---: | ---: | ---: | :--- |
| `GateHouse.nwd` | 571,422 | 431 | Meters | 2,662 | 2,386 | 47,225 | 614 | 64 | 3 | OK (`4 ms`, `notes []`) |
| `forge-test.nwd` | 3,333,133 | 448 | Feet | 4,308 | 17,731 | 1,997,363 | 1,640 | 206 | 13 / 15 | OK (`21 ms`, `notes [Units]`, 5개 레벨 검출) |
| `Chair.nwd` | 73,563 | 431 | Millimeters | — | 26 | 6,964 | 12 | 6 | 0 | OK (`notes []`, 일본어 원본 파일명 정상 디코딩) |
| `BCCCH_BIM_Coordination_Model_251024.nwd` | 25,675,348 | 451 | Feet | — | 49,766 | 7,569,308 | 9,467 | 1,085 | 53 / 83 | OK (`notes []`, 11개 Revit 모델 통합, 5개 레벨 검출) |
| `bleachers-three-row.nwd` | 40,412 | 448 | Unknown | — | 37 | 0 | 2 | — | 1 | `notes [Records(37)]` — 지오메트리 레코드 미지원 |
| `elevator-cabin.nwd` | 12,309 | 448 | Unknown | — | 56 | 0 | 2 | — | 1 | `notes [Records(56)]` — 지오메트리 레코드 미지원 |
| `escalator.nwd` | 187,687 | 448 | Unknown | — | 3,354 | 0 | 2 | — | 1 | `notes [Records(3354)]` — 지오메트리 레코드 미지원 |
| `pallet-racking-bay.nwd` | 20,540 | 448 | Unknown | — | 258 | 0 | 2 | — | 1 | `notes [Records(258)]` — 지오메트리 레코드 미지원 |
| `pergola-3x4m.nwd` | 13,549 | 448 | Unknown | — | 23 | 0 | 2 | — | 1 | `notes [Records(23)]` — 지오메트리 레코드 미지원 |
| `rooftop-hvac-unit.nwd` | 79,852 | 448 | Unknown | — | 147 | 0 | 2 | — | 1 | `notes [Records(147)]` — 지오메트리 레코드 미지원 |
| `shipping-container-20ft.nwd` | 42,748 | 448 | Unknown | — | 526 | 0 | 2 | — | 1 | `notes [Records(526)]` — 지오메트리 레코드 미지원 |
| `spiral-stair.nwd` | 139,725 | 448 | Unknown | — | 269 | 0 | 2 | — | 1 | `notes [Records(269)]` — 지오메트리 레코드 미지원 |
| `exist_3d_Model.nwd` | 482,897,772 | 448 | Meters | 3,234,616 | 7,525,412 | 515,109,134 | 3,234,290 | — | — | OK (`8,056 ms`, `notes []`) |
| `new_3d_model.nwd` | 162,350,980 | 448 | Meters | 2,621,116 | 1,362,146 | 122,533,047 | 1,710,509 | — | — | OK (`2,241 ms`, `notes [Units]`) |

## 현재 값 (2027-01-02, 공개 12종)

`3c193fb`을 새로 받은 사본에서 `scripts/get-nwd-samples.ps1`로 받은 12개로 `cargo test nwd:: -- --include-ignored --nocapture`를 돌린 결과입니다. 33개 시험 통과, `12 files opened, 12 with geometry records: 25057 read, 70163 refused`. 큰 로컬 샘플 2종은 공개하지 않으므로 이번에 다시 재지 않았습니다.

| 파일명 | 메시 | 삼각형 | 요소(elem) | 단위 | notes | 달라진 점 |
| :--- | ---: | ---: | ---: | :--- | :--- | :--- |
| `GateHouse.nwd` | 2,386 | 47,225 | 614 | 1000 mm | `[]` | 같음 |
| `forge-test.nwd` | 17,731 | 1,997,363 | 1,640 | 304.8 mm | `[Units]` | 같음 |
| `Chair.nwd` | 26 | 6,964 | 12 | 1 mm | `[]` | 같음 |
| `BCCCH_BIM_Coordination_Model_251024.nwd` | 49,766 | 7,569,308 | 9,467 | 304.8 mm | `[]` | 같음 |
| `bleachers-three-row.nwd` | 37 | 6,956 | 2 | 없음 → 1000 mm | `[]` | 삼각형 0 → 6,956, `Records(37)` 없어짐 |
| `elevator-cabin.nwd` | 56 | 1,348 | 2 | 없음 → 1000 mm | `[]` | 삼각형 0 → 1,348, `Records(56)` 없어짐 |
| `escalator.nwd` | 3,354 | 14,028 | 2 | 없음 → 1000 mm | `[]` | 삼각형 0 → 14,028, `Records(3354)` 없어짐 |
| `pallet-racking-bay.nwd` | 258 | 3,160 | 2 | 없음 → 1000 mm | `[]` | 삼각형 0 → 3,160, `Records(258)` 없어짐 |
| `pergola-3x4m.nwd` | 23 | 4,324 | 2 | 없음 → 1000 mm | `[]` | 삼각형 0 → 4,324, `Records(23)` 없어짐 |
| `rooftop-hvac-unit.nwd` | 147 | 8,192 | 2 | 없음 → 1000 mm | `[]` | 삼각형 0 → 8,192, `Records(147)` 없어짐 |
| `shipping-container-20ft.nwd` | 526 | 3,652 | 2 | 없음 → 1000 mm | `[]` | 삼각형 0 → 3,652, `Records(526)` 없어짐 |
| `spiral-stair.nwd` | 269 | 13,754 | 2 | 없음 → 1000 mm | `[]` | 삼각형 0 → 13,754, `Records(269)` 없어짐 |

`nwdle` 8종은 단위 정보가 없어 1000 mm(미터)로 읽고, 트리는 노드 2개뿐이라 요소가 2개입니다(파일 자체가 최소형 컨테이너). 아래 1번 이슈는 `d93055a`에서 해결됐습니다.

## 발견된 주요 이슈 및 개선 제안

1. **`andrewprograms/nwdle` 픽스처 8종 전량 `Records(N)` 경고 / 삼각형 0건**:
   - 8종 모두 컨테이너(`#LcUStream-V1.1`, version 448)와 메시 레코드 개수는 인식되나, `unit Unknown` / `loader ""` 상태이며 모든 지오메트리 레코드가 디코딩되지 않고 `notes [Records(N)]`로 건너뛰어졌습니다.
   - 개선 제안: `src/nwd/geom.rs`에서 `nwdle`가 생성하는 지오메트리 레코드 변형/플래그를 분석해 지원 범위를 확장할 필요가 있습니다.
2. **UTF-8 BOM 처리**:
   - `src/nwd/check.rs`에서 `NWD_FILES` 파일을 읽을 때 `strip_prefix('\u{feff}')`를 적용하면 Windows PowerShell로 생성된 파일 목록에서도 첫 파일명이 오염되지 않습니다.
