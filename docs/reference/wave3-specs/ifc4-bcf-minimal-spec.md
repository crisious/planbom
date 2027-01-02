# 순수 Rust IFC4 & BCF 2.1/3.0 최소 구현 스펙 노트

> **작성일**: 2026-12-27  
> **기반 모듈**: `src/stepout.rs`(ISO 10303-21 Part 21 작성기), `src/clash.rs`(간섭 검토), `src/raster.rs`(오프스크린 스냅샷)  
> **목표**: 외부 C++ 의존성 없이 데스크톱 및 단일 HTML 웹판(`wasm32`)에서 공통 동작하는 경량 OpenBIM 교환 계층

---

## 1. IFC4 (`.ifc`) 최소 엔티티 계층

### 1.1 공간 계층 (Spatial Hierarchy)
```text
IfcProject
 └── IfcSite
      └── IfcBuilding
           └── IfcBuildingStorey (Project.levels[] 매핑)
                ├── IfcWall (건축 벽)
                ├── IfcColumn (기둥)
                ├── IfcDuctSegment (덕트)
                ├── IfcPipeSegment (배관)
                └── IfcCableCarrierSegment (케이블 트레이)
```

### 1.2 공종별 필수 엔티티 & `PredefinedType`
| PlanBOM 요소 | IFC4 엔티티 | `PredefinedType` 기본값 | 권장 `Qto_*` 속성 세트 |
| :--- | :--- | :--- | :--- |
| 덕트 (`Duct`) | `IfcDuctSegment` | `.RIGIDSEGMENT.` | `Qto_DuctSegmentBaseQuantities` (`Length`, `OuterSurfaceArea`, `CrossSectionArea`) |
| 배관 (`Pipe`) | `IfcPipeSegment` | `.RIGIDSEGMENT.` | `Qto_PipeSegmentBaseQuantities` (`Length`, `OuterSurfaceArea`) |
| 트레이 (`Tray`) | `IfcCableCarrierSegment` | `.CABLETRAYSEGMENT.` | `Qto_CableCarrierSegmentBaseQuantities` (`Length`) |
| 벽 (`Wall`) | `IfcWall` | `.STANDARD.` | `Qto_WallBaseQuantities` (`Length`, `Height`, `GrossSideArea`) |

### 1.3 `src/stepout.rs` 재사용 포인트
- `StepWriter`의 `#id = ENTITY(...);` 시퀀스 관리 및 `CARTESIAN_POINT` / `DIRECTION` 헬퍼를 그대로 재사용.
- 헤더의 `FILE_SCHEMA(('AUTOMOTIVE_DESIGN'));`만 `FILE_SCHEMA(('IFC4'));`로 분리하면 Part 21 문법 검증을 통과.
- 모든 치수는 mm 단위로 통일(`IFCUNITASSIGNMENT`에 `SIUNIT(.LENGTHUNIT.,.MILLI.,.METRE.)`).

---

## 2. BCF 2.1 / 3.0 (`.bcfzip`) 최소 패키지 구조

```text
issues.bcfzip
├── bcf.version                  # <?xml version="1.0"?><Version VersionId="2.1"/>
└── <topic-guid>/
    ├── markup.bcf               # 이슈 제목, 상태(Open/Resolved), 유형(Clash), 생성일, 작성자, 댓글
    ├── viewpoint.bcfv           # 카메라(PerspectiveCamera/OrthogonalCamera), 선택 요소 GUID 목록
    └── snapshot.png             # src/raster.rs 오프스크린 렌더링 이미지
```

### 2.1 `src/clash.rs` 연동 필드 매핑
- `Topic.Title`: 간섭 유형 요약 (예: `Duct vs Pipe Clash`)
- `Topic.TopicStatus`: `Open` (초기값)
- `Topic.Priority`: 중첩 깊이 기반 `Critical` / `Normal` / `Low`
- `Viewpoint.Components.Selection`: 충돌한 두 부재의 결정론적 IFC GlobalId(UUID 기반 22자 Base64 압축)
- `snapshot.png`: 해당 간섭 바운딩 박스 중심으로 줌인된 3D 오프스크린 캡처
