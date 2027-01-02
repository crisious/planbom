# NWD 호환성 보강 및 검증 고도화 개발 명세·계획서

- **작성일**: 2026-12-26
- **대상 저장소**: `planbom` (`bom_like_plan`)
- **근거 자료**:
  - [nwd-samples/README.md](../nwd-samples/README.md) — 14종 NWD 실증 검증 결과
  - [nwd-samples/nwdle-records-rca.md](../nwd-samples/nwdle-records-rca.md) — `nwdle` 8종 `Records(N)` 원인 분석 보고서
- **문서 상태**: Phase 1~3 구현, `web/PlanBOM.html` 재패키징 및 `origin/main` 푸시 완료 (`d93055a`)

---

## 1. 배경 및 기준선 (Baseline)

### 1.1 14종 NWD 검증 데이터셋 현황

| 구분 | 파일 수 | 버전 범위 | 파일 크기 | 최대 규모 | 현재 상태 |
| :--- | :---: | :---: | :--- | :--- | :--- |
| 공개 정상 샘플 (`GateHouse`, `forge-test`, `Chair`, `BCCCH`) | 4 | `v431` ~ `v451` | 73.6 KB ~ 25.7 MB | 7.57M 삼각형 | **PASS** |
| 로컬 초대형 샘플 (`exist_3d_Model`, `new_3d_model`) | 2 | `v448` | 162.4 MB ~ 482.9 MB | 515.1M 삼각형 | **PASS** (최대 8.06s) |
| 공개 `nwdle` 픽스처 (`bleachers-three-row` 외 7종) | 8 | `v448` | 12.3 KB ~ 187.7 KB | 3,354 레코드 | **FAIL** (`notes [Records(N)]`, 삼각형 0건) |

### 1.2 해결 대상 문제 정의

1. **지오메트리 파서 거부 (`src/nwd/geom.rs`)**: `nwdle` 8종 파일의 모든 삼각형 메시 레코드(`class == 94`, 총 4,670개)가 노멀 슬롯 필수 강제 및 8바이트 정렬 강제로 인해 `None`을 반환하며 스킵된다.
2. **최소형 컨테이너 하류 UX (`nwimport.rs`, `nwlink.rs`, `nwqty.rs`, `nwui.rs`)**: `LcOpNwdPartition` 및 `LcOpNwdLogicalHierarchy`가 없는 최소형 NWD(`unit_mm == None`, `loader == ""`, `nodes == 2`)를 Import/Link할 때의 동작을 명문화하고 빈 결과/단위 추정 안내를 검증해야 한다.
3. **검증 스크립트 UTF-8 BOM 취약점 (`src/nwd/check.rs`)**: PowerShell 등으로 생성된 `NWD_FILES` 목록 파일에 UTF-8 BOM(`\u{feff}`)이 포함되면 첫 줄 파일명이 오염된다.

---

## 2. Phase 1 — 지오메트리 파서(`src/nwd/geom.rs`) 호환성 보강 명세

### 2.1 `class == 94` 노멀 미포함(`!has_dirs`) 레코드 디코딩 (`geom.rs:510-526`)

- **현황**:
  - `geom.rs:514`는 이미 `g.nrm.push(if turned { s.dirs[i] } else { [0; 3] });`로 노멀 부재 시 영벡터(`[0i8; 3]`)를 저장한다.
  - 그러나 직후 `geom.rs:516-520`에서 `class == 94 => { has_dirs.then_some(())?; RecKind::Tri }`로 노멀 슬롯(`has_dirs`)을 필수 강제하여 즉시 `None`을 반환한다.
- **하류 렌더러 사용처 확인 및 설계 결정**:
  - `src/raster.rs:505-507`에서 `bt.geos.normals(rec)`를 읽어 `pl.at(p, n)`으로 넘기며, `src/raster.rs:453-471`(`fn face`)에서 `e == 0.0 && v.iter().all(|c| c.a == 0.0 && c.b == 0.0)` 조건을 만족할 경우 **정점 3개의 외적으로 면 법선(face normal)을 자동 계산**한다.
  - `nwview.rs`, `view3d.rs`는 `Geos::nrm`을 직접 참조하지 않는다.
  - **결정: ① 영벡터(`[0i8; 3]`) 폴백으로 충분하다.** 파서 단계에서 면 법선을 미리 합성할 필요가 없으며, 메모리 및 로딩 시간 추가 비용도 없다.
- **구현 명세 (`src/nwd/geom.rs:516-520`)**:
  ```rust
  let kind = match class {
      94 => RecKind::Tri, // has_dirs == false인 경우 nrm에 [0; 3] 유지 (raster.rs:462에서 면 법선 자동 계산)
      95 => {
          (!uv).then_some(())?;
          RecKind::Line
      }
      _ => RecKind::Point,
  };
  ```

### 2.2 레코드 종료 정렬(`Cur::end()`) 완화 (`geom.rs:248-251`)

- **현황**:
  - `Cur::end()`가 `self.pad(8)?;`만 허용하여 4바이트 정렬로 끝나는 레코드(예: `rooftop-hvac-unit.nwd` `rec0` 148 B, `148 % 8 == 4`)가 실패한다.
  - 실제로 `nwdle` 8종 4,670개 레코드 중 **4,483개(96.0%)가 `len % 8 == 4`**, 187개(4.0%)가 `len % 8 == 0`이다.
- **안전성 기준**:
  - `damaged_files_do_not_crash` 테스트 안전성을 유지하려면 임의의 쓰레기 바이트가 남는 것을 허용해서는 안 되며, **4바이트 정렬 경계까지의 0-패딩**과 **남은 바이트가 4바이트 이하(8바이트 정렬 경계 이내)의 전부 `0`**인 경우만 허용한다.
- **구현 명세 (`src/nwd/geom.rs:248-251`)**:
  ```rust
  fn end(&mut self) -> Option<()> {
      self.pad(4)?;
      let rest = self.d.len().checked_sub(self.p)?;
      if rest > 0 && rest <= 4 {
          self.pad(8)?;
      }
      (self.p == self.d.len()).then_some(())
  }
  ```

### 2.3 8종 `nwdle` 픽스처 정량 수용 기준 (Expected Output Table)

`node` 스크립트(`dump_nwd.js`와 동일한 컨테이너/레코드 파싱 로직에 `!has_dirs` 및 `pad(4)`/`pad(8)` 완화 적용)로 미리 계산한 **정확한 기대값**이다. Phase 1 구현 후 `cargo test` 및 `figures_of_real_files` 결과가 아래와 정확히 일치해야 하며 `notes []`가 되어야 한다.

| 파일명 | 기대 레코드 수 | 정점(vertices) | 삼각형(triangles) | `mod 8 == 0` | `mod 8 == 4` | 바운딩 박스 (`lo .. hi`, 파일 좌표) |
| :--- | ---: | ---: | ---: | ---: | ---: | :--- |
| `bleachers-three-row.nwd` | 37 / 37 | 14,208 | 6,956 | 37 | 0 | `[-1.80, -1.16, 0.00] .. [1.80, 0.90, 1.86]` |
| `elevator-cabin.nwd` | 56 / 56 | 4,044 | 1,348 | 7 | 49 | `[-0.90, -0.80, 0.00] .. [0.90, 0.80, 2.38]` |
| `escalator.nwd` | 3,354 / 3,354 | 42,084 | 14,028 | 14 | 3,340 | `[-0.80, -0.63, -0.30] .. [6.00, 0.63, 3.96]` |
| `pallet-racking-bay.nwd` | 258 / 258 | 6,256 | 3,160 | 0 | 258 | `[-1.35, -0.55, 0.00] .. [1.35, 0.55, 3.00]` |
| `pergola-3x4m.nwd` | 23 / 23 | 2,208 | 4,324 | 23 | 0 | `[-1.50, -2.00, 0.00] .. [1.50, 2.00, 2.50]` |
| `rooftop-hvac-unit.nwd` | 147 / 147 | 24,576 | 8,192 | 13 | 134 | `[-1.10, -0.70, -0.12] .. [1.10, 0.70, 1.21]` |
| `shipping-container-20ft.nwd` | 526 / 526 | 10,956 | 3,652 | 18 | 508 | `[-3.03, -1.22, 0.00] .. [3.03, 1.22, 2.59]` |
| `spiral-stair.nwd` | 269 / 269 | 40,982 | 13,754 | 75 | 194 | `[-0.95, -0.95, 0.00] .. [0.95, 0.95, 3.80]` |
| **합계 (Total)** | **4,670 / 4,670** | **145,314** | **55,414** | **187** | **4,483** | 전량 미터(m) 스케일 |

---

## 3. Phase 2 — 최소형 컨테이너(`unit Unknown`, 트리 부재) 하류 파이프라인 대응 명세

실제 코드 대조 결과, `unit_mm == None`에 대한 방어 로직은 **이미 대부분 구현**되어 있다.

| 파일 | 위치 | 현재 동작 | 보강 필요 여부 |
| :--- | :--- | :--- | :--- |
| `src/nwlink.rs` | `667-669`, `1013`, `1078` | `self.m.unit_mm.unwrap_or_else(\|\| guess_unit([0, 1, 2].map(\|k\| self.m.hi[k] - self.m.lo[k])))`로 바운딩 박스 크기 기반 단위 자동 추정 | Phase 1 완료 후 8종 바운딩 박스가 채워지므로 `guess_unit`이 실제 m 단위를 정상 추정하는지 검증 테스트 추가 |
| `src/nwimport.rs` | `586-600` | `f.m.unit_mm.is_none()`일 때 `Auto (guess: ...)` 표시 및 `"파일에 단위가 적혀 있지 않아 크기로 추정했습니다. 실제 크기를 확인하세요."` 경고 배너 출력, 사용자 수동 단위 콤보박스 제공 | 유지 (이미 완비) |
| `src/nwimport.rs` | `615-617` | `f.info.levels.is_empty()`일 때 `"파일에 레벨이 없어 1층만 만듭니다."` 안내 표시 | 유지 (이미 완비) |
| `src/nwqty.rs` | `238`, `300`, `682` | `f.m.unit_mm.unwrap_or(1.0)` 및 `s.link.unit_mm` 사용 | 논리 트리/속성 없는 2-node 파일에서 빈 물량 테이블 시 예외 없음 확인 |
| `src/nwui.rs` | `757`, `778-780`, `1303` | 링크 속성 패널에서 단위 수동 변경 가능(`nwd_link_unit`), 부재 수·삼각형 수·크기 표시 | 유지 (이미 완비) |

- **검증 항목**: `nwdle` 8종을 Import/Link할 때:
  1. `unit_mm == None` 경고 및 `guess_unit` 결과가 미터(`1000.0`)로 추정되는지 확인.
  2. 2D 평면/3D 뷰(`raster.rs`)에서 면 법선 자동 계산으로 정상 음영 렌더링되는지 확인.
  3. `clash.rs` 및 `nwqty.rs`에서 트리 부재(`nodes == 2`) 시 패닉이나 오탐 없이 빈/단일 항목 결과를 반환하는지 확인.

---

## 4. Phase 3 — 검증 인프라 및 회귀 테스트 게이트 체계화 (`src/nwd/check.rs`)

### 4.1 `NWD_FILES` UTF-8 BOM 제거 수정 명세

- **대상 위치**: `src/nwd/check.rs` 내 `std::fs::read_to_string(list)` 호출 지점:
  - `check.rs:79`, `98`, `135`, `195`, `242`, `373`, `440`, `640` (총 8곳)
- **권장 리팩토링**: 헬퍼 함수 1개를 도입하여 8곳의 중복 읽기를 통합하고 UTF-8 BOM(`\u{feff}`)을 일괄 제거한다.
  ```rust
  fn read_nwd_list() -> Vec<(String, String)> {
      let Ok(list) = std::env::var("NWD_FILES") else { return vec![] };
      let text = std::fs::read_to_string(list).unwrap_or_default();
      text.strip_prefix('\u{feff}')
          .unwrap_or(&text)
          .lines()
          .filter_map(|line| line.split_once('|').map(|(a, b)| (a.to_string(), b.to_string())))
          .collect()
  }
  ```

### 4.2 2단계 테스트 게이트 (Test Gates)

1. **Fast Gate** (`files-downloaded-12.txt`, 공개 12종, 목표 **< 1초**):
   - 실행: `$env:NWD_FILES="nwd-samples\files-downloaded-12.txt"; cargo test --release nwd::check::figures_of_real_files -- --ignored --nocapture`
   - 통과 기준: 12종 전량 `notes []`, `nwdle` 8종 합계 `4,670` 레코드 / `145,314` 정점 / `55,414` 삼각형 일치.
2. **Full Stress Gate** (`files-all-14.txt`, 초대형 2종 포함 14종, 목표 **< 12초**):
   - 실행: `$env:NWD_FILES="nwd-samples\files-all-14.txt"; cargo test --release nwd::check::figures_of_real_files -- --ignored --nocapture`
   - 통과 기준: 14종 전량 파싱 성공 (`exist_3d_Model.nwd` 515.1M 삼각형 약 8초, `new_3d_model.nwd` 122.5M 삼각형 약 2.2초).
3. **웹 빌드 검증**:
   - 실행: `web/build-web.ps1`
   - 확인 기준: 컴파일 성공 및 WASM 메모리 한도(`MOST = 700MB`) 내 동작 확인.

---

## 5. Phase 4 — 중장기 확장 로드맵 및 마일스톤 체크리스트

### 5.1 중장기 확장 항목

- 독립 `.nwc` 캐시 파일 직접 파싱 검증 데이터셋 확보 및 회귀 테스트 추가.
- 구버전(`v300` 미만) 컨테이너/포맷 지원 여부 결정 및 안내 문구(`NwErr::Old`) 점검.
- 비삼각형 지오메트리(선 `class == 95`, 점 `Point`) 샘플 확보 및 렌더링 회귀 검증.
- 플랜트(E3D)/IFC 속성 탭 매핑 고도화 (`nwplant.rs`).

### 5.2 실행 체크리스트 (DAG 순서)

- [x] **Phase 1-1**: `src/nwd/geom.rs:516-520`에서 `class == 94`의 `has_dirs.then_some(())?;` 제거
- [x] **Phase 1-2**: `src/nwd/geom.rs:248-251`의 `Cur::end()`를 `pad(4)` + 최대 4바이트 0-패딩 허용으로 완화 (추가: `nwdle`의 `0xF0` 리터럴 인덱스 처리를 위해 `Cur::tokens`에서 `next == 0 && (k as usize) < fresh` 허용)
- [x] **Phase 3-1**: `src/nwd/check.rs`에 `read_nwd_list()` 헬퍼 도입 (UTF-8 BOM 제거 및 단위 테스트 추가)
- [x] **Phase 1-3**: Fast Gate (`files-downloaded-12.txt`) 실행 및 8종 정량 기대값(4,670 레코드 / 145,314 정점 / 55,414 삼각형, `notes []`) 100% 일치 확인 (0.26s)
- [x] **Phase 2**: 최소형 컨테이너(`unit_mm == None`, `nodes == 2`)의 `guess_unit`, 3D 음영 렌더링, 물량/간섭 검토 안전 동작 확인 (기존 107개 단위 테스트 전량 통과)
- [x] **Phase 3-2**: Full Stress Gate (`files-all-14.txt`, 16.54s), `cargo build --release`, `cargo check --target wasm32-unknown-unknown` 통과 (경고 0건)
- [x] **Phase 3-3**: `src/nwd/check.rs` 내 모든 `NWD_FILES` 읽기를 `read_nwd_list()`로 통일, `web/PlanBOM.html` 단일 웹 파일 재패키징(5,764,318 bytes / 5.50 MB), `cargo test`(107 passed, 0 failed) 및 Fast Gate(12/12 pass, 0.30s) 통과 확인 후 `main` 커밋·`origin/main` 푸시 완료 (`d93055a`)
- [x] **Phase 4**: `nwplant.rs` `DN`/`NPS` 호칭경·중량·IFC 매핑 보강 및 `nwd/geom.rs` `RecKind::Line`/`Point` 결정론적 단위 테스트 추가 (Wave 2 Stage 2, 배포 완료 `cb05570`)

### 5.3 리스크 및 롤백 기준

- **리스크**: `Cur::end()` 완화 시 손상된 파일의 비정상 레코드가 통과될 가능성.
- **완화/롤백 기준**: `damaged_files_do_not_crash` 및 기존 6종 정상 파일(`GateHouse`, `forge-test`, `Chair`, `BCCCH`, `exist_3d_Model`, `new_3d_model`)의 레코드 수·바운딩 박스가 1바이트라도 변동하면 즉시 롤백한다.
