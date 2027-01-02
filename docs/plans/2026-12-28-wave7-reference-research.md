# PlanBOM Wave 7 심층 자료 조사 보고서

- **작성일**: 2026-12-28
- **기준선**: `planbom` `main` HEAD `a0a0fd0` (Wave 6 배포 완료)
- **상세 기술 스펙 노트**:
  - [mep-load-kec-nfpc-engineering-spec.md](../reference/wave7-specs/mep-load-kec-nfpc-engineering-spec.md)
  - [cobie24-bcf-import-tab-handover-spec.md](../reference/wave7-specs/cobie24-bcf-import-tab-handover-spec.md)

---

## 1. 조사 개요 및 목적

Wave 6(`a0a0fd0`) 완료 시점의 PlanBOM은 **56개 Rust 모듈, 60,845 LOC, 166개 단위 테스트, 27종 내장 MCP 도구**를 갖춘 순수 Rust MEP BIM 플랫폼이다. 본 보고서는 차기(**Wave 7**) 개발에 필요한 5대 실무 표준 영역을 조사하고, 현행 코드베이스와의 격차(As-Is vs Industry Standard) 및 순수 Rust + `wasm32` 구현 적합성을 평가한다.

---

## 2. 5대 핵심 영역 조사 결과 및 출처

### 2.1 실별 냉난방 열부하 · 기계설비법(TAB) · 내재 탄소(LCA)
- **핵심 기준**:
  - **ASHRAE 183 / Fundamentals**: 현열/잠열 열평형 및 간이 부하밀도(`90~150 W/m2` 일반 사무실 기준) -> 급기 풍량(`CMH = Q_s_kW * 3600 / (rho * cp * dT)`) 및 냉온수 유량(`LPM = Q_total_kW * 14.33 / dT_w`) 역산.
  - **기계설비법(제15/16/21조)**: 착공전 확인, 사용전 검사, 정기 성능점검 및 **TAB(시험·조정·평가)** 풍량·수량 밸런싱 측정 기록표 작성 의무.
  - **내재 탄소(LCA, A1-A3 `kgCO2e`)**: 아연도강판 덕트(`2.0~3.0 kgCO2e/kg`), 강관/동관/PVC관, 보온재 중량 기반 탄소배출량 산정.
- **참고 출처**: [engcost.or.kr](https://www.engcost.or.kr), [tab.or.kr](https://www.tab.or.kr), [iesve.com](https://www.iesve.com)

### 2.2 한국전기설비규정 (`KEC 232.3.9`) 분전반 · 차단기 · 단선결선도(SLD)
- **핵심 기준**:
  - **전압강하 허용치**: 저압 수전 조명 `<= 3%`, 기타 `<= 5%` (100m 초과 시 `+0.005%/m`, 최대 `+0.5%`). 고압 이상 수전 조명 `<= 6%`, 기타 `<= 8%`. 간선+분기 누적값 기준 판정.
  - **보호협조 공식**: `I_b <= I_n <= I_z` 및 `1.45 * I_z >= I_2`.
  - **차단기 정격**: `MCCB` `AT/AF` 선정 및 인체보호용 `ELCB` `30mA (0.03s)` 기준. 단락전류 차단용량 최소 `10 kA` 기본 적용.
- **참고 출처**: [tessol.com](https://www.tessol.com), [inup.co.kr](https://www.inup.co.kr), [buiyeobaek.com](https://www.buiyeobaek.com), [ls-electric.com](https://www.ls-electric.com)

### 2.3 위생·소방 수리계산 (`NFPC 103` & `Hunter FU` / `DFU`)
- **핵심 기준**:
  - **NFPC 103 스프링클러**: 최불리 말단 폐쇄형 헤드 방수압 `>= 0.1 MPa`, 방수량 `>= 80 L/min`, Hazen-Williams(`C=120`) 배관 마찰손실 검증(`P_L = 6.05e5 * Q^1.85 * D^-4.87 * C^-1.85 * L` [bar]).
  - **Hunter FU / DFU**: 소방 수리계산과 구분하여 위생 급수/배수 배관의 동시사용유량(`LPM`) 및 구배 산정에 통계적 부하단위 테이블 적용.
- **참고 출처**: [moducbt.com](https://www.moducbt.com), NFPC 103 / NFTC 103

### 2.4 공공 BIM 납품·협업 표준 (`COBie 2.4` & `BCF 2.1` 역임포트)
- **핵심 기준**:
  - **COBie 2.4**: 8대 핵심 시트(`Facility`, `Floor`, `Space`, `Type`, `Component`, `System`, `Connection`, `Attribute`).
  - **BCF 2.1 `.bcfzip` 역임포트**: `<topic-guid>/markup.bcf` 및 `viewpoint.bcfv` 파싱을 통해 외부 BIM 도구(Revit/Navisworks/BIMcollab)의 이슈·카메라 뷰포인트·선택 `IfcGuid`를 PlanBOM 3D 뷰어로 매핑.
- **참고 출처**: [github.com/buildingSMART/BCF-XML](https://github.com/buildingSMART/BCF-XML), [bimcollab.com](https://www.bimcollab.com), [kelarpacific.com](https://www.kelarpacific.com)

### 2.5 차세대 2D/3D BIM 뷰어 UX (`Section Box` / `Heatmap` / `Live Co-Design`)
- 상용 BIM 뷰어(Navisworks / MagiCAD / Dalux / Speckle)는 공통적으로 (1) Z축/3축 **Section Box(단면 박스/클리핑 평면)**, (2) 유속·압력손실·전압강하·공사비·탄소배출량 **컬러 히트맵 오버레이**, (3) 이슈 뷰포인트 즉시 점프 및 에이전틱 설계 루프 검증을 제공한다.

---

## 3. PlanBOM (`a0a0fd0`) As-Is vs Industry Standard 비교

| 영역 | 현행 (`a0a0fd0`) | 산업 표준 / 목표 (Wave 7) | 순수 Rust + `wasm32` 적합성 |
| :--- | :--- | :--- | :---: |
| 열부하 -> 풍량/유량 | `airflow.rs`에서 풍량/정압 계산 (실별 열부하 입력 수동) | `Room` 기반 자동 냉난방 열부하(`W/m2`) -> `CMH`/`LPM` 역산 | 상 (순수 수식/테이블) |
| KEC 분전반 / SLD | `mepeng.rs` 트레이 충전율·기초 전압강하 | KEC 232.3.9 누적 전압강하, `I_b<=I_n<=I_z`, MCCB/ELCB 표, 벡터 PDF 단선결선도 | 상 (`pdfplot.rs` 재활용) |
| 소방/위생 수리계산 | `mepeng.rs` 일반 Hazen-Williams | `NFPC 103` 말단 `0.1MPa/80L/min` 검증 + `Hunter FU/DFU` | 상 (순수 수식) |
| 내재 탄소 (LCA) | `kestimate.rs` 공사비 3분할만 제공 | 자재 중량 기반 `kgCO2e` 산정 + 리포트/히트맵 연동 | 상 (기존 BOM 재활용) |
| COBie 2.4 / TAB | `openbim.rs` IFC4 + BCF 2.1 내보내기만 | COBie 2.4 8대 시트 CSV/JSON + 기계설비법 TAB 기록표 + `import_bcf_zip` | 상 (`ziputil.rs` 확장) |
| 3D 뷰어 UX | `view3d.rs` 기본 3D/오비트/선택 | 3D Section Box 클리핑 + 엔지니어링 히트맵 오버레이 | 상 (순수 소프트웨어/egui 렌더) |
