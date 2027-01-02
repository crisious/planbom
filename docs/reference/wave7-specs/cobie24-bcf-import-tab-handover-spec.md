# PlanBOM Wave 7 기술 스펙 노트 2: COBie 2.4 · BCF 2.1 역임포트 · 기계설비법 TAB

- **작성일**: 2026-12-28
- **기준선**: `planbom` `main` HEAD `a0a0fd0`
- **목적**: 순수 Rust(`ziputil.rs` + `serde_json` + 자체 경량 XML/CSV 파서)로 외부 라이브러리 없이 구현할 수 있는 인수인계·협업·법규 리포트 스키마 정리

---

## 1. COBie 2.4 필수 8대 시트 컬럼 명세 (CSV/JSON 교환 포맷)

조달청 시설사업 BIM 적용 지침 및 NBIMS-US V3(COBie 2.4) 기준. PlanBOM에서는 각 시트를 UTF-8 No-BOM CSV(`cobie_<sheet>.csv`) 및 통합 JSON(`cobie-2.4.json`)으로 동시 출력한다.

| 시트명 | 필수 컬럼 | PlanBOM 매핑 출처 |
| :--- | :--- | :--- |
| `Facility` | `Name`, `CreatedBy`, `CreatedOn`, `Category`, `ProjectName`, `SiteName`, `LinearUnits`, `AreaUnits`, `CurrencyUnit`, `Description` | 프로젝트 메타데이터, `millimeters`, `squaremeters`, `KRW` |
| `Floor` | `Name`, `CreatedBy`, `CreatedOn`, `Category`, `Elevation`, `Height`, `Description` | `Project.levels` (층고·레벨명) |
| `Space` | `Name`, `CreatedBy`, `CreatedOn`, `Category`, `FloorName`, `Description`, `UsableHeight`, `GrossArea`, `NetArea` | `Room` 요소 (면적·용도·층) |
| `Type` | `Name`, `CreatedBy`, `CreatedOn`, `Category`, `Description`, `AssetType`, `Manufacturer`, `ModelNumber`, `ExpectedLife`, `WarrantyDurationUnit` | MEP 카탈로그/규격별 고유 타입 |
| `Component` | `Name`, `CreatedBy`, `CreatedOn`, `TypeName`, `Space`, `Description`, `SerialNumber`, `InstallationDate`, `TagNumber`, `BarCode` | 개별 `Elem` 인스턴스 + `spool_id`/장비태그 |
| `System` | `Name`, `CreatedBy`, `CreatedOn`, `Category`, `ComponentNames`, `Description` | `PipeSys` / `DuctSys` / 분전반 계통 |
| `Connection` | `Name`, `CreatedBy`, `CreatedOn`, `ConnectionType`, `SheetName`, `RowName1`, `RowName2`, `Description` | 포트 연결 위상(`IfcRelConnectsPorts` 대응) |
| `Attribute` | `Name`, `CreatedBy`, `CreatedOn`, `Category`, `SheetName`, `RowName`, `Value`, `Unit`, `Description` | `ESP`, `TDH`, `kgCO2e`, `KEC 전압강하`, `내진태그` |

---

## 2. BCF 2.1 `.bcfzip` 역임포트 (`import_bcf_zip`) 스펙

외부 BIM 도구(Revit / Navisworks / Solibri / BIMcollab)에서 내보낸 `.bcfzip` 파일을 메모리 버퍼(`&[u8]`)로 파싱한다.

### 2.1 컨테이너 구조
```text
issues.bcfzip
├── bcf.version               # <Version VersionId="2.1"/>
└── <topic-guid>/
    ├── markup.bcf            # 이슈 제목, 상태, 우선순위, 작성자, 댓글
    ├── viewpoint.bcfv        # 카메라 위치/방향/시야각 + 선택/표시 GUID 목록
    └── snapshot.png          # (선택) 미리보기 이미지 바이트
```

### 2.2 최소 파싱 대상 XML 태그
- **`markup.bcf`**:
  - `<Topic Guid="..." TopicType="..." TopicStatus="...">`
  - `<Title>`, `<Priority>`, `<CreationDate>`, `<CreationAuthor>`, `<AssignedTo>`, `<Description>`
  - `<Comment Guid="...">` -> `<Date>`, `<Author>`, `<Comment>`
- **`viewpoint.bcfv`**:
  - `<PerspectiveCamera>` (또는 `<OrthogonalCamera>`):
    - `<CameraViewPoint><X>..</X><Y>..</Y><Z>..</Z></CameraViewPoint>` (m 단위 -> mm 변환 `* 1000.0`)
    - `<CameraDirection><X>..</X><Y>..</Y><Z>..</Z></CameraDirection>`
    - `<CameraUpVector><X>..</X><Y>..</Y><Z>..</Z></CameraUpVector>`
  - `<Components><Selection><Component IfcGuid="..."/></Selection></Components>`
- **순수 Rust 구현 규칙**:
  - 기존 `src/ziputil.rs`의 ZIP 디코딩(또는 `flate2` Deflate)을 확장해 바이트 슬라이스에서 엔트리를 추출.
  - 외부 XML 크레이트 없이 경량 태그 스캐너(`extract_xml_tag_text`)로 안전하게 파싱(잘못된 엔트리는 skip하고 경고 목록 반환).
  - `wasm32` 완전 호환(파일 경로 미사용, `&[u8]` 입력 전용).

---

## 3. 기계설비법 착공전/사용전 확인 및 TAB 측정 기록표 필드 명세

### 3.1 법적 체크리스트 (기계설비법 제15조/제16조/제21조)
| 구분 | 점검 항목 | PlanBOM 자동 검증 소스 | 판정 기준 |
| :--- | :--- | :--- | :--- |
| 착공전 확인 | 실별 냉난방 열부하 산정서 포함 여부 | `hvacload` 모듈 결과 | 전 실(`Room`) 부하 산정 완료 |
| 착공전 확인 | 덕트/배관 규격·유속·정압/양정 적정성 | `airflow.rs`, `mepeng.rs` | `ESP/TDH` 및 허용 유속 충족 |
| 착공전 확인 | 내진 버팀대·소방 배관 수리계산 적합성 | `fabspool.rs`, `nfpc` 검증 | 말단 `>= 0.1 MPa`, `>= 80 L/min` |
| 사용전 검사 | 기기/배관 스풀 제작도 및 물량 일치성 | `fabspool.rs`, `pdfplot.rs` | 스풀 번호·도면 시트 매핑 |
| TAB 시운전 | 공기분배계통 풍량 밸런싱 기록표 | `tab_report` (CSV/MD) | 설계풍량 대비 `+-10%` 이내 기준 양식 |
| TAB 시운전 | 물분배계통 수량 밸런싱 기록표 | `tab_report` (CSV/MD) | 설계유량 대비 `+-10%` 이내 기준 양식 |

### 3.2 TAB 측정 기록표 CSV 컬럼 (`tab-balancing-sheet.csv`)
`계통명, 장비/디퓨저ID, 층, 실명, 항목(풍량/수량), 단위(CMH/LPM), 설계값, 1차측정값, 조정후측정값, 편차(%), 판정(합격/재조정), 비고`
