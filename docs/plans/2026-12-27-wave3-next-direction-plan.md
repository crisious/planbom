# PlanBOM Wave 3 차기 개발 방향 및 단계별 실행 계획서

> **작성일**: 2026-12-27  
> **상태**: 배포 완료 (`d9fafe5`)  
> **기반 커밋**: `cb05570` (Wave 2 배포 완료)  
> **연계 조사서**: [2026-12-27-wave3-reference-research.md](./2026-12-27-wave3-reference-research.md)  
> **기술 스펙 노트**: [ifc4-bcf-minimal-spec.md](../reference/wave3-specs/ifc4-bcf-minimal-spec.md)

---

## 1. PlanBOM 현재 성숙도 진단 (As-Is vs To-Be Gap 매트릭스)

Wave 2(`cb05570`) 기준 `src/`에는 46개 Rust 모듈과 `cad/`, `nwd/` 서브패키지가 구축되어 있으며, 2D/3D 작도·DWG/DXF/NWD 파서·간섭 검토·풍량 계산·판금 BOM·`PlanScript`·라이브 GUI 브리지 MCP·순수 Rust `STEP` 내보내기까지 탄탄한 기반을 갖추고 있습니다.

| 영역 | 현재 상태 (As-Is) | 실무 도입 병목 (Gap) | Wave 3 목표 (To-Be) |
| :--- | :--- | :--- | :--- |
| **적산 / 원가** | `schedule.rs`, `cadqty.rs`, `nwqty.rs`에서 단순 물량·표준 단가 집계 | 재/노/경 3분할 일위대가, 할증률, 보온/도장/슬리브 부대 물량, 조달청 C3R/갑지·을지 양식 부재 | 한국형 3분할 일위대가 엔진, 보온·외장·방청·슬리브 동시 산출, C3R XML 내보내기 |
| **MEP 엔지니어링** | `airflow.rs` 덕트 풍량/등마찰 사이징, `autoroute.rs` 직교·장애물 AABB 우회 | 수배관 마찰손실/관경 선정, 케이블 트레이 채움률·단위중량, 간섭 자동 우회 크로싱, 층간 입상, BWO 슬리브 부재 | Hazen-Williams/Darcy-Weisbach 수배관 계산, 트레이 60% 채움률 경고, 45°/90° Auto-Crossing 및 Riser/BWO 자동 생성 |
| **도면 인식 / 비교** | `underlay.rs` DWG/DXF 벡터 밑그림, `nwlink.rs` 참조 모델 링크 | PDF/이미지 래스터 밑그림 축척 보정, 심볼 패턴 카운팅, 구버전 vs 신버전 리비전 증감(VE) 비교 부재 | 래스터 2점 축척 보정, 템플릿 매칭 심볼 일괄 카운팅, 리비전 Diff 색상 시각화 및 증감 내역서 |
| **OpenBIM 교환** | `stepout.rs` 순수 Rust STEP AP214 작성, `clash.rs` 내부 간섭 목록, `raster.rs` 스냅샷 | 외부 BIM(Revit/Navisworks/Solibri)과 양방향 교환하는 IFC4 및 BCF 이슈 교환 부재 | 순수 Rust IFC4(`.ifc`) 내보내기(단일 HTML 웹판 포함) 및 BCF 2.1 `.bcfzip` 간섭 이슈 내보내기 |

---

## 2. 4대 전략 방향(Strategic Pillars) 및 우선순위 평가표

| 순위 | 전략 방향 | 실무 가치 (Impact) | 구현 난이도 (Effort) | `wasm32` 단일 HTML 호환 | 3종 AI CLI / MCP 시너지 | 추천 트랙 |
| :---: | :--- | :---: | :---: | :---: | :---: | :--- |
| **1** | **Phase A: 한국형 일위대가·보온/도장 정밀 적산 & C3R** | 5 / 5 | 2 / 5 | 5 / 5 (완전 순수 Rust) | 4 / 5 (`export_boq_c3r`) | 즉시 착수 권장 |
| **2** | **Phase D: 순수 Rust IFC4 & BCF OpenBIM 교환** | 5 / 5 | 2 / 5 | 5 / 5 (`stepout.rs` 재사용) | 5 / 5 (`export_ifc`, `export_bcf`) | 단기 고효율 |
| **3** | **Phase B: 수배관·전장 계산 + Auto-Crossing/입상/BWO** | 5 / 5 | 4 / 5 | 5 / 5 | 5 / 5 (`AUTOSIZE_PIPE`, `AUTOCROSS`) | 핵심 엔진 확장 |
| **4** | **Phase C: 이미지 밑그림·심볼 카운팅·리비전 Diff** | 4 / 5 | 4 / 5 | 4 / 5 (이미지 디코드 용량 관리) | 4 / 5 (AI 검수·VE 요약) | 중기 확장 |

---

## 3. 단계별 상세 개발 로드맵 (Phase A ~ Phase D)

### Phase A — 한국형 3분할 일위대가·부대 물량 정밀 적산 & C3R 내보내기
- **목표**: 단순 물량표를 실무 입찰·발주에 바로 쓸 수 있는 **재료비/노무비/경비 3분할 일위대가 + 보온/도장/슬리브 부대 물량 + 갑지/을지/C3R XML**로 승격합니다.
- **신규/수정 모듈**:
  - 신규 `src/boq.rs`: 3분할 일위대가 구조체(`UnitPriceItem { material, labor, expense, waste_pct, height_factor }`), 간접공사비 원가계산서 계산기, C3R XML 직렬화기.
  - 수정 `src/schedule.rs`, `src/cadqty.rs`, `src/nwqty.rs`: 배관/덕트 보온 체적(`π(D+t)tL`), 외장/도장 표면적(`π(D+2t)L`, `2(W+H)L`), 관통 슬리브 개소 자동 합산.
  - 수정 `src/mcp.rs`: `export_boq_c3r` 도구 추가.
- **정량 수용 기준**:
  - 배관·덕트 샘플 프로젝트에서 보온/도장/슬리브 물량이 수계산 대비 오차 1% 미만.
  - 생성된 C3R XML이 UTF-8 유효 XML이며 재/노/경 합계가 갑지 총괄표와 정확히 일치.
- **리스크 및 대응**: 표준품셈 연도별 단가 변동 → 외부 JSON/CSV 단가 테이블 임포트 슬롯을 기본 제공.
- **실행 체크리스트**:
  - [x] `kestimate.rs` 3분할 일위대가 및 할증 계수 모델 구현
  - [x] 보온·외장·방청 도장·관통 슬리브 동시 산출 공식 연동
  - [x] 갑지/을지/일위대가표/수량산출근거서 및 C3R XML/CSV 내보내기 구현
  - [x] 단위 테스트 및 `wasm32` 빌드 검증 (최종 `148 passed; 0 failed; 18 ignored`)

### Phase B — 수배관·전장 계산 & 간섭 자동 우회/입상/관통 슬리브(BWO)
- **목표**: MagiCAD·`ShipCAD-Craft` 수준으로 **수배관 유압 계산**, **트레이 채움률(60% 경고)**, **간섭 자동 우회 크로싱(45°/90°)**, **층간 입상(Riser)**, **관통 개구부(BWO)**를 자동화합니다.
- **신규/수정 모듈**:
  - 신규 `src/hydronics.rs`: Hazen-Williams(급수/소화) 및 Darcy-Weisbach(냉온수) 마찰손실 계산기 및 추천 관경 산출.
  - 신규 `src/traycalc.rs`: 케이블 트레이 채움률(%), 단위중량(kg/m), 60% 초과 경고 배지.
  - 수정 `src/autoroute.rs`: 굽힘 비용(`1회 = 0.25m`) 기반 `A*` 탐색 확장 및 45°/90° Duck-under / Jump-over 오프셋(`auto_crossing`) 생성.
  - 수정 `src/clash.rs`: 벽·슬래브 교차점을 BWO 슬리브 박스로 자동 변환.
- **정량 수용 기준**:
  - Hazen-Williams / Darcy-Weisbach 샘플 유량·관경 케이스에서 기준 표 대비 오차 2% 이내.
  - 트레이 채움률 60% 초과 시 UI 경고 및 BOM 요약 노출.
  - 교차 배관 대상 `auto_crossing` 실행 후 재간섭 검토 건수 0건 확인.
- **리스크 및 대응**: 다중 연속 교차 시 과도한 오프셋 누적 → 최소 직관 길이 임계값과 최대 우회 횟수 제한.
- **실행 체크리스트**:
  - [x] `mepeng.rs` 유량·마찰손실(Hazen-Williams)·추천 관경 자동 반영 및 테스트
  - [x] 케이블 트레이 채움률 60% 경고·전압강하 및 중량 집계
  - [x] Auto-Crossing(간섭 우회 오프셋) 및 층간 Riser 연결 (`AUTOCROSS`, `RISER`)
  - [x] 벽/슬래브 관통 BWO 슬리브 자동 생성 연동 (`BWO`)

### Phase C — 래스터 밑그림 2점 축척 보정·심볼 자동 카운팅·리비전 비교(VE)
- **목표**: DWG/DXF가 없는 현장에서도 PDF/스캔 이미지 밑그림 위에 **2점 축척 보정 → 심볼 템플릿 일괄 카운팅**을 수행하고, 구버전/신버전 모델의 **리비전 증감(VE) 내역서**를 즉시 생성합니다.
- **신규/수정 모듈**:
  - 수정 `src/underlay.rs`: 래스터 이미지 밑그림 레이어 및 2점 거리 입력 캘리브레이션(`unit_mm` 자동 산출).
  - 신규 `src/symcount.rs`: 사용자 지정 영역 템플릿 기반 정규화 매칭(NCC/엣지), 후보 오버레이 검수 후 일괄 부재 배치.
  - 신규 `src/revdiff.rs`: 두 `Project` 또는 NWD 스냅샷 비교 → 추가(초록)/삭제(빨강)/변경(노랑) 분류 및 `boq.rs` 연동 증감 내역서 생성.
- **정량 수용 기준**:
  - 2점 축척 보정 후 기준 치수 측정 오차 0.5% 이내.
  - 리비전 비교 테스트 세트에서 추가·삭제·규격 변경 부재 탐지 재현율 100%.
- **리스크 및 대응**: 저해상도/회전된 스캔 도면의 오탐 → 자동 배치 전 반드시 사용자 검수 토글(Bluebeam 방식) 제공.
- **실행 체크리스트**:
  - [x] `revdiff.rs` PNG 래스터 밑그림 디코딩·평면 렌더링 및 2점 축척 보정 UI 구현
  - [x] 템플릿 매칭(NCC/NMS) 심볼 일괄 카운팅·배치 구현
  - [x] 구/신버전 프로젝트 리비전 비교(VE) 및 증감 내역서 출력

### Phase D — 순수 Rust IFC4 (`.ifc`) & BCF 2.1 (`.bcfzip`) OpenBIM 교환
- **목표**: 외부 C++ 라이브러리 없이 `stepout.rs`를 확장해 데스크톱·단일 HTML 웹판 모두에서 **IFC4 내보내기**와 **BCF 2.1 간섭 이슈 내보내기**를 지원합니다.
- **신규/수정 모듈**:
  - 신규 `src/ifcout.rs`: `IfcProject` → `IfcBuildingStorey` → `IfcWall` / `IfcDuctSegment` / `IfcPipeSegment` / `IfcCableCarrierSegment` + `Qto_*BaseQuantities` 생성.
  - 신규 `src/bcfout.rs`: `clash.rs` 결과와 `raster.rs` 스냅샷을 `bcf.version`, `markup.bcf`, `viewpoint.bcfv`, `snapshot.png`로 ZIP 패키징.
  - 수정 `src/mcp.rs`: `export_ifc`, `export_bcf` 도구 추가.
- **정량 수용 기준**:
  - 출력된 `.ifc`가 IFC4 Part 21 문법을 준수하고 주요 `Qto_*` 수량이 `schedule.rs`와 일치.
  - 출력된 `.bcfzip`이 압축 해제 시 필수 XML 3종 + PNG 스냅샷 구조를 충족.
- **리스크 및 대응**: IFC GlobalId 중복 방지 → 요소 ID 기반 결정론적 UUID→IFC Base64 압축 함수 구현.
- **실행 체크리스트**:
  - [x] `openbim.rs` `IFC4` 공간 계층·MEP 세그먼트/`Qto_*` 익스포터 및 왕복 임포터 구현
  - [x] `BCF 2.1` `.bcfzip` 패키저(오프스크린 PNG 스냅샷 내장) 및 `clash.rs` 연동
  - [x] MCP `export_ifc4`, `import_ifc`, `export_bcf_zip` 도구 및 단위 테스트 추가

---

## 5. 최종 검증 결과 (2026-12-27)

- **단위 테스트**: `cargo test` — `148 passed; 0 failed; 18 ignored` (경고 0건)
- **공개 NWD 12종 Fast Gate**: `17 passed; 0 failed` (`nwd::` ignored 테스트)
- **Release 빌드**: `cargo build --release` 통과 (경고 0건)
- **WASM 빌드**: `cargo check --target wasm32-unknown-unknown` 통과 (경고 0건)
- **구현 모듈**: `src/kestimate.rs`, `src/mepeng.rs`, `src/openbim.rs`, `src/revdiff.rs` 및 `app.rs`, `ribbon.rs`, `panels.rs`, `planscript.rs`, `mcp.rs` 연동 완료

---

## 4. 의사결정 가이드 (오너 선택 옵션)

1. **추천안 (빠른 실무 체감 — Phase A + Phase D 우선)**: 기존 `schedule.rs`와 `stepout.rs` 자산을 바로 재사용하므로 난이도가 가장 낮으면서 입찰(C3R/일위대가)과 외부 BIM 협업(IFC4/BCF) 효과를 즉시 얻을 수 있습니다.
2. **엔지니어링 심화안 (Phase B 우선)**: 수배관 마찰손실 계산, 트레이 채움률(60% 경고), 간섭 자동 우회 크로싱을 먼저 도입해 설계 자동화 완성도를 끌어올립니다.
3. **전체 순차 진행안 (A → D → B → C)**: 4개 Phase를 단계별 검증 게이트(`cargo test`, `wasm32` check, release build)와 함께 순차 배포합니다.
