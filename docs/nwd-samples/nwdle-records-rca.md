# `nwdle` 8종 NWD 샘플 `notes [Records(N)]` 지오메트리 미추출 원인 분석 보고서

- **분석 대상**: `nwd-samples/` 내 `andrewprograms/nwdle` 테스트 픽스처 8종 (v448)
  - `bleachers-three-row.nwd` (37 records)
  - `elevator-cabin.nwd` (56 records)
  - `escalator.nwd` (3,354 records)
  - `pallet-racking-bay.nwd` (258 records)
  - `pergola-3x4m.nwd` (23 records)
  - `rooftop-hvac-unit.nwd` (147 records)
  - `shipping-container-20ft.nwd` (526 records)
  - `spiral-stair.nwd` (269 records)
- **비교 정상 파일**: `GateHouse.nwd` (v431), `forge-test.nwd` (v448)
- **분석 원칙**: `planbom` 소스 코드 무수정 (읽기 전용 분석)

---

## 1. 핵심 요약 (Executive Summary)

8종 파일 모두 컨테이너 언패킹 및 `LcOpNwdFragments` 파싱은 정상 동작하지만, `LcOpNwdGeometry`의 **모든 삼각형 메시 레코드(`class == 94`)**가 `src/nwd/geom.rs`의 `decode()`에서 거부되어 `Warn::Records(N)`으로 기록되고 정점·삼각형이 `0`건으로 스킵된다.

직접적인 원인은 `src/nwd/geom.rs`의 **2가지 엄격한 가정**이다.

1. **주원인 — 노멀(normal) 슬롯 필수 강제 (`geom.rs:437-440`)**
   - PlanBOM은 `class == 94`(삼각형 메시)에서 `has_dirs.then_some(())?;`로 버텍스 노멀 슬롯이 **반드시 존재**해야 한다고 가정한다.
   - 그러나 `nwdle` 8종 픽스처(Innerscene CC0 모델 기반 최소형 NWD)는 UV·노멀·컬러 슬롯이 모두 `0`(미포함)이다. 따라서 **모든 레코드가 이 라인에서 즉시 `None`을 반환**하며 실패한다.
2. **부원인 — 레코드 끝 8바이트 정렬 강제 (`geom.rs:208-211`)**
   - `Cur::end()`가 `self.pad(8)?;`를 호출하여 레코드 길이가 8의 배수일 것을 강제한다.
   - 실제 `rooftop-hvac-unit.nwd`의 `rec0`는 **148바이트**(`148 % 8 == 4`, 4바이트 정렬만 적용)이므로, 노멀 필수 조건만 제거해도 `c.end()`에서 `None`으로 실패한다.

부수 현상(`unit Unknown`, `loader ""`, `nodes 2`, `poses 1`)은 **8종 파일 자체가 3개 엔트리만 가진 최소형 컨테이너**이기 때문에 발생한다.

---

## 2. PlanBOM 코드 내 `Records(N)` 발생 지점 및 파싱 흐름

1. `src/nwd/mod.rs` (`load()`):
   - `geom::read(&c, e)`가 `(geos, clouds, texts, bad)`를 반환.
   - `bad > 0`이면 `warns.push(Warn::Records(bad))`를 기록.
   - `nwdle` 8종은 모든 레코드가 실패하여 `bad == N`(전체 레코드 수)이 되고 `notes [Records(N)]`가 출력됨.
2. `src/nwd/geom.rs` (`read()`):
   - 파일 전체에 대해 3가지 `How` 모드를 순서대로 시도:
     1. `How { bits: 16, plain: false, version }`
     2. `How { bits: 8, plain: false, version }`
     3. `How { bits: 16, plain: true, version }`
   - 세 모드 모두 `decode()`에서 `None`을 반환하므로 실패한 모든 레코드가 `nothing(&g)`(빈 레코드)로 대체되고 `bad` 카운트가 증가.
3. `src/nwd/geom.rs` (`decode()`):
   - `class == 94` (삼각형 메시) 분기:
     ```rust
     let kind = match class {
         94 => {
             has_dirs.then_some(())?; // <-- 주원인: 노멀(slot 103) 미포함 시 즉시 None
             RecKind::Tri
         }
         ...
     ```
   - `Cur::end()`:
     ```rust
     fn end(&mut self) -> Option<()> {
         self.pad(8)?; // <-- 부원인: 4바이트 정렬 레코드(예: 148 bytes)에서 EOF 실패
         (self.p == self.d.len()).then_some(())
     }
     ```

---

## 3. `andrewprograms/nwdle` 교차 검증 및 컨테이너 구조 비교

- `andrewprograms/nwdle`의 `readme.md`에 따르면 테스트 픽스처 8종은 **[Innerscene](https://www.innerscene.com/)에서 CC0로 제공한 모델**이다.
- `dump_nwd.js`로 컨테이너 디렉토리를 직접 덤프한 결과:

| 파일 | 헤더 | 엔트리 수 | 주요 엔트리 |
| :--- | :--- | :---: | :--- |
| `elevator-cabin.nwd` | `#LcUStream-V1.1 binary double release C lichunk-008` | **3** | `LcOpDBCache`, `cache\LcOpNwdGeometry`, `cache\LcOpNwdFragments` |
| `rooftop-hvac-unit.nwd` | `#LcUStream-V1.1 binary double release C lichunk-008` | **3** | `LcOpDBCache`, `cache\LcOpNwdGeometry`, `cache\LcOpNwdFragments` |
| `GateHouse.nwd` (정상, v431) | `#LcUStream-V1.1 binary double release C lichunk-008` | **37** | `LcOpNwdGeometryCompress`, `LcOpNwdPartition`, `LcOaPartitionProps`, `LcOpNwdLogicalHierarchy`, `LcOpNwdFragments`, `LcOpNwdGeometry` 등 |
| `forge-test.nwd` (정상, v448) | `#LcUStream-V1.1 binary double release C lichunk-008` | **28** | `LcOpNwdGeometryCompress`, `LcOpNwdPartition`, `LcOaPartitionProps`, `LcOpNwdLogicalHierarchy`, `LcOpNwdFragments`, `LcOpNwdGeometry` 등 |

- 또한 `nwdle` 8종 컨테이너는 파일 끝 트레일러의 디렉토리 포인터가 없는 구조로, `container.rs`의 fallback `#LcUStream` 검색으로 정상 열린다.

---

## 4. `rooftop-hvac-unit.nwd` `rec0` (148바이트) 바이트 덤프

`dump_nwd.js`로 압축 해제한 `rooftop-hvac-unit.nwd` 첫 번째 레코드(`class == 94`, 길이 148바이트)의 실제 레이아웃:

| 오프셋 | 값 (i32 / hex) | 의미 | PlanBOM 파서 상태 |
| :---: | :--- | :--- | :--- |
| `0..4` | `100` | Object ID | OK |
| `4..8` | `94` | Class (Triangle mesh) | OK |
| `8..12` | `101` | Attr ID (positions) | OK |
| `12..16` | `60` | Attr type (f32×3 positions) | OK |
| `16..20` | `6` | `n = 6` vertices | OK |
| `20..24` | `18` | `floats = 18` (`m = 6` unique vertices) | OK (`plain: false` 모드) |
| `24..96` | 18 × `f32` | 정점 좌표 6개 (`(-1.1, 0.7, 0.0)` 등) | OK |
| `96..100` | `0` | UV 슬롯 (없음) | OK |
| `100..104` | **`0`** | **Normal 슬롯 (없음, `has_dirs == false`)** | **FAIL (`geom.rs:438`)** |
| `104..108` | `0` | Color 슬롯 (없음) | OK |
| `108..112` | `2` | `m = 2` triangle strips | OK |
| `112..116` | `2` | `bits = 2` (packed strip lengths) | OK |
| `116..120` | `2` | strip count = 2 | OK |
| `120..124` | `0xF0000000` | packed 2-bit lengths: `[3, 3]` (삼각형 2개) | OK |
| `124..128` | `6` | `k = 6` corner indices | OK |
| `128..146` | `f0 00 00` .. `f0 00 05` | token list: literal `[0, 1, 2, 3, 4, 5]` | OK |
| `146..148` | `00 00` | 4바이트 정렬 패딩 (`p == 148 == d.len()`) | **FAIL (`geom.rs:209` `pad(8)`)** |

---

## 5. 부수 현상 원인 규명

1. **`unit Unknown` (`unit_mm == None`) / `loader ""`**:
   - `mod.rs`의 `where_from()`은 `LcOpNwdPartition`, `LcOpDBCache`(`le64(0) == 7` 바이너리 헤더), `m.sources`(`LcOpNwdLogicalHierarchy` 내부) 3곳에서만 단위·로더를 읽는다.
   - `nwdle` 8종에는 `LcOpNwdPartition`과 `LcOpNwdLogicalHierarchy`가 **아예 없고**, `LcOpDBCache`에는 바이너리 헤더 대신 단순 ASCII 파일명 문자열(`"elevator cabin.nwd"`, `"rooftop hvac unit.nwd"` 등)만 들어 있다.
   - 따라서 `unit_mm == None`, `loader == ""`, `source == ""`는 **스트림 부재로 인한 정상 동작**이다.
2. **`nodes 2`, `poses 1`**:
   - `LcOpNwdLogicalHierarchy` 부재로 `load()`가 루트 더미 노드 1개를 생성하고, 모든 fragment가 참조하는 노드를 매핑하기 위해 리프 더미 노드 1개를 추가하여 `nodes == 2`가 된다.
   - `LcOpNwdFragments` 자체는 정상 언패킹·파싱된다(예: `elevator-cabin.nwd` 56개, `rooftop-hvac-unit.nwd` 147개 fragment).

---

## 6. 향후 파서 보강 시 수정 위치 및 방법

1. **`src/nwd/geom.rs:437-440`**
   - `class == 94`에서 `has_dirs.then_some(())?;` 제거 (노멀이 없는 삼각형 메시 허용).
   - 노멀이 없는 경우 기존 코드(`geom.rs:425`)가 이미 `g.nrm.push([0; 3])`으로 안전하게 처리함.
2. **`src/nwd/geom.rs:208-211`**
   - `Cur::end()`에서 `self.pad(8)?;` 대신 `self.pad(4)?;` 또는 남은 바이트가 모두 `0`이고 8바이트 이하일 때 허용하도록 완화 (`self.p % 8 == 4 && self.p == self.d.len()` 허용).
3. **추가 영향 없음**:
   - 위 두 곳만 보강하면 `nwdle` 8종의 `LcOpNwdGeometry` → `LcOpNwdFragments` → 바운딩박스(`lo`/`hi`) 계산까지 즉시 연결된다.
   - 단, 파일 자체가 3-entry 최소형이므로 트리 계층·속성·단위 정보는 계속 비어 있다.

---

## 7. 참고 스크립트

- 분석 덤프 스크립트: `dump_nwd.js`(분석에 쓴 스크립트, 저장소에는 없음)
