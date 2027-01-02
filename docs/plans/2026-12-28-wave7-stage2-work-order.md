# 2단계 작업 지시서: 자동 설계 모델과 점수를 정직하게 만들기

대상 저장소: `planbom` (main, HEAD 13c05e2 + 커밋되지 않은 1단계 수정). 아래 줄 번호는 이 작업 트리 기준이다.
2zd 반영본(2026-12-30). 아래 최초 구현 단계의 줄 번호와 예시 수량은 당시 기준이다. 수직 연결(VL)은 실연장으로 보온·외장·배관 도장에 한 번 반영한다. 층간 입상(RS)은 두 끝의 작은 단면으로 설치비를 따로 산출하고 입상 전용 부속·마감은 미산정으로 표시한다. 기본 오피스 견적은 슬리브 포함 129,177,599원, 제외 124,282,937원이다.


## 0. 공통 규칙

- 1단계의 미커밋 수정을 되돌리지 않는다. A를 끝내고 시험까지 통과한 뒤 B를 시작한다.
- 순수 Rust만 쓴다. 데스크톱과 wasm32 빌드 모두 경고 0건이어야 한다. 화면에는 내장 글꼴에 있는 글자만 쓴다(가운뎃점 대신 `/`나 쉼표).
- 기존 프로젝트 파일이 그대로 열려야 한다. 저장되는 구조체에 필드를 더하면 `#[serde(default)]`를 붙인다.
- 실패를 `if let Ok`나 `unwrap_or_default`로 삼키지 않는다. 모든 실패는 문제 목록에 남는다.
- **A만 끝낸 상태로 배포하지 않는다.** 옛 채점기가 A의 모델에 거의 만점을 주기 때문이다.

### 이미 정한 기본값

| 항목 | 기본값 |
|---|---|
| 프리셋 풍량(550/900/450/650/550) | CMH로 본다. CFM 입력은 1.699011을 곱한다. |
| 프리셋 목표 점수(90/95) | 유지한다. 품질 점수와 판정은 따로 보이며, 가정값 항목이 있어 기본 실행은 `조건부`(종료 코드 3)이다. (2단계 B 지시 1.1로 고침) |
| 가정값으로 계산한 항목 | 품질 점수에는 Model과 같이 모두 넣고, `모델 값으로 확인한 비율`(model_basis_pct)과 판정 `조건부`로 구분한다. (지시 1.1로 고침) |
| 리턴 공기 | 천장 속 리턴으로 가정하고 보고서에 적는다. 리턴 덕트는 만들지 않는다. |
| 기계실 | 구역마다 남측 첫 실에서 폭 4,000 mm를 떼어 만든다. |
| 기존 모델 | `new`(새 프로젝트)가 기본이다. `current`는 대상 층이 비어 있을 때만 허용한다. |
| N+1, 음압, 방화구획 | 만들지 않으므로 프리셋 이름과 설명에서 뺀다. JSON 키는 유지한다. |

### 범위 밖

- 3단계: MCP 응답 형식, AI CLI 연결, 샌드박스 허용 목록의 없는 도구 이름(`check_clashes`, `check_airflow` 등).
- 4단계: 소화배관망 추적, NFPC `schedule_violations` 점수화, 용도별 전기 부하, 분전반별 부하표.
- 5단계에 남은 항목은 COBie 참조, BCF, 3D 화면과 일반 외부 IFC의 추가 호환이다. 자체 IFC4의 계통·장비·실 왕복은 2단계에서 처리했다.

---

# A부. 모델 생성

## A1. 계산 태그와 해석 함수 (`src/mepeng.rs`)

1. `pub fn note_val(note: &str, key: &str) -> Option<f32>`를 추가한다.
   - 공백으로 나눈 토큰 중 `KEY=숫자단위` 꼴만 읽고 단위 글자는 무시한다. 음수, NaN, 무한대는 `None`이다.
   - `EQ=5`에서 `Q`가 읽히면 안 된다.
   - 쓰는 태그: `AUTOROUTE Q=1650CMH`, `AUTOROUTE Q=131.9LPM`, `AUTOROUTE HEADS=6`, `AUTOROUTE A=130MM2`, `AUTOROUTE SLOPE=1/100`. 입상은 `RISER L1->L3 이름` 뒤에 태그를 붙인다.
2. `analyze_hydronics`(187): 배관에 Q 태그가 있으면 그 유량을 쓰고, 없으면 지금처럼 가정 유속을 쓴다.
   - `PipeSys::Fire`는 행에서 빼고 `HydronicReport.fire_skipped: usize`로 센다.
   - 그러면 `apply_recommended_pipe_sizes`(249)도 소화배관을 바꾸지 않는다.
   - `analyze_critical_index_runs`(329)도 같은 유량 함수를 쓰고 Fire를 뺀다.
3. `analyze_cable_trays`(652): 프로젝트 누적 길이 방식을 없애고 분전반별 경로로 바꾼다.
   - 층별로 트레이 끝점을 3차원 50 mm 이내로 묶어 그래프를 만든다. 다른 트레이의 중간에 닿은 끝점은 그 자리에서 나눈다.
   - 시작점은 분전반 외곽 +200 mm 안의 트레이 끝점이며, 이때는 평면 거리로 본다. Dijkstra로 거리를 구하고, 분전반이 여럿이면 가까운 쪽에 속한다.
   - 추가 필드: `TrayCalcRow.feeder_len_m`, `TrayCalcRow.panel_id: Option<u64>`, `TrayReport.feeders: Vec<TrayFeeder{panel_id, worst_len_m, worst_dv_pct, tray_id}>`.
   - 분전반에 닿지 않는 덩어리는 `panel_id=None`이다. 길이는 그 덩어리의 가장 긴 경로로 잡고 `분전반 미연결`이라고 표시한다.
   - 충전율은 `A=` 태그가 있으면 그 값을, 없으면 기존 12,000 mm2 가정을 쓴다.
4. `auto_resolve_crossings`(765): 나뉜 조각이 원래 요소의 `mark`와 `note`를 이어받게 한다. 자동 설계에서는 호출하지 않는다.
5. `pub fn create_riser_stubs(proj, spec: &RiserSpec) -> Vec<u64>`를 추가한다.
   - `RiserSpec{kind, x, y, z_by_level, size_by_level, dir, from, to, tag}`이고 길이는 200 mm다. 안쪽 끝이 (x, y)이며 본관과 같은 높이에 놓는다.
   - 기존 `create_vertical_riser`(895)는 수동 명령용으로 남긴다.

## A2. 경로 엔진 (`src/autoroute.rs`)

1. 표본 방식인 `seg_hits_rect`(85-95)와 `seg_hits_aabb_2d`(315-325)를 정확한 선분-상자 구간 판정 하나로 바꾼다. 경계에 닿기만 하면 충돌이 아니다(여유 0.5 mm). 길이 0인 선분은 점으로 본다.
2. `ObstacleBox`(99)는 그대로 둔다. 새 엔진은 `ObstacleBox3{min:[f32;3], max:[f32;3]}`(프로젝트 절대 좌표)를 받고, 경로 높이 범위와 겹치는 상자만 쓴다. 층 기둥은 전 층고 상자로 넣는다.
3. 다음 타입과 함수를 추가한다.

```rust
pub struct RouteTarget { pub id: u64, pub p: P2, pub demand: f64 }
pub struct RouteSeg { pub a: P2, pub b: P2, pub demand: f64, pub width: f32 }
pub struct RouteTree { pub segs: Vec<RouteSeg>, pub unreached: Vec<u64>, pub blocked: Vec<usize>, pub max_path_mm: f32 }
pub struct TreeOpts<'a> { pub width: &'a dyn Fn(f64) -> f32, pub max_per_side: Option<usize>,
    pub walls: &'a [(P2, P2, f32)], pub boxes: &'a [ObstacleBox3], pub lanes_y: &'a [f32], pub z: (f32, f32) }
pub fn plan_tree(root: P2, targets: &[RouteTarget], o: &TreeOpts) -> RouteTree
```

4. `plan_tree` 알고리즘. 순서와 동점 규칙까지 그대로 구현해야 A8의 숫자가 나온다.
   1. 간선 후보: 세로 간선(x 고정)과 가로 간선(y 고정) 각각에 대해 시작점 좌표, 대상들의 서로 다른 좌표, 대상 좌표의 최소-최대 중앙을 쓴다. 가로 간선에는 `lanes_y`(복도 중심선)를 더한다.
   2. 후보마다 선을 만든다. 간선은 시작점과 모든 대상을 덮는 구간이다. 시작점 연결선은 시작점에서 간선까지 수직이다. 가지는 간선 방향 좌표(1 mm 반올림)가 같은 대상을 한 줄로 묶는다.
   3. `max_per_side`가 있으면 한 가지의 한쪽 대상 수가 그 값을 넘는 후보를 버린다.
   4. 같은 직선 위에서 겹치거나 맞닿은 선은 합친다. 대상, 교차점, 분기점에서 모두 나눈다.
   5. 시작점에서 Dijkstra로 나무를 만들고 말단부터 수요를 더한다. 수요가 0인 조각은 지운다.
   6. 총길이가 짧은 순으로 정렬한다. 차이가 1 mm 이하면 세로 간선이 먼저이고, 그다음은 좌표가 작은 쪽이다.
   7. 앞에서부터 검사해 처음 통과한 후보를 쓴다. 검사 항목은 네 가지다.
      - 도달하지 못한 대상이 없다.
      - 조각 폭의 절반과 벽 두께의 절반을 더한 거리 안에서 벽과 나란히 달리지 않는다.
      - 평행한 두 조각이 길이 방향으로 겹칠 때 중심 간격이 `(폭1+폭2)/2+50` 이상이다.
      - 장애물 상자와 겹치지 않는다.
   8. 간선 하나로 되는 후보가 없으면 간선 수 k를 2~10으로 늘린다. 서로 다른 대상 좌표를 정렬해 연속된 k묶음으로 나눈다(q번째 묶음은 `floor(q*n/k)..floor((q+1)*n/k)`). 각 간선은 묶음의 가운데 두 좌표의 평균에 놓는다. 간선들은 시작점 좌표나 복도 중심선을 지나는 횡주관 하나로 잇는다.
   9. 장애물 때문에 모두 탈락하면 장애물 조건만 뺀 최단 후보를 고른다. 막힌 조각은 `route_orthogonal_with_obstacles`로 우회하고, 그래도 막히면 직선으로 두고 `blocked`에 넣는다.
   10. 벽이나 평행 조건까지 만족하는 후보가 없으면 가장 짧은 후보를 쓰되, 위반 조각을 `blocked`에 넣는다.
   - 대상 0개는 빈 나무다. 시작점과 1 mm 이내인 대상은 조각 없이 도달로 본다. 같은 점의 대상은 수요를 더한다. NaN 좌표는 `unreached`다.
5. `route_orthogonal_with_obstacles`(114-175): 마지막 줄의 막힌 L자 반환은 유지한다. 막힘 여부를 함께 돌려주는 내부 함수를 새로 만들어 새 엔진과 `route_tie_in`이 쓰게 한다.
6. 층별 함수: `route_level_ducts`, `route_level_fire`, `route_level_hydronic`, `route_level_trays`. 반환값은 `RouteReport{created, skipped, unreached, blocked, max_path_mm, reason: Option<String>}`이다.
   - 덕트: 급기와 환기의 시작점은 Ahu, Fcu, Custom이고 배기의 시작점은 Fan이다. Pump와 Chiller는 쓰지 않는다. 이미 덕트에 닿은 디퓨저는 건너뛴다. 크기는 `airflow::suggest(누적 풍량, h0, 한계)`로 정한다.
   - 소화: 헤드만 대상이고 `max_per_side=8`이다. 관경은 하류 헤드 수로 `nfpc103_recommended_dn_for_heads`를 쓴다. 시작점은 소화 입상이나 기존 소화배관이며, 없으면 0개와 이유를 돌려준다.
   - 냉온수: AHU마다 HwSupply와 HwReturn을 입상까지 잇는다. 유량은 구역 실의 `chilled_water_lpm` 합이고 관경은 `recommend_pipe_dn(q, 120, 1.8, 350)`이다. 응축수는 Sanitary DN40, 바닥 위 150 mm, `SLOPE=1/100`이다.
   - 트레이: 시작점은 분전반만, 대상은 조명과 AHU다. 단면적은 `130*ceil(조명 수/10) + 170*AHU 수` mm2이고, 폭은 `max(150, recommend_tray_width(단면적, 100, 40))`이다.
7. 기존 `autoroute_level_ducts/pipes/trays`는 서명을 유지하고 새 함수를 부른다. `route_tie_in`(331)의 덕트 연결 대상에서 Pump와 Chiller를, 배관 연결 대상에서 Terminal을 뺀다. 막힌 채 연결하면 결과 문구에 `장애물 통과 n구간`을 넣는다.

## A3. 층 계획 (`src/floorplan.rs` 신규, `main.rs`에 `mod` 추가)

프로젝트를 바꾸지 않는 순수 함수로 만든다. 그래야 손계산 시험이 쉽고, B의 입력 검사도 같은 함수를 쓴다.

```rust
pub fn plan_level(s: &LevelSpec) -> Result<LevelPlan, Vec<String>>
pub fn apply_level_plan(proj: &mut Project, level: usize, plan: &LevelPlan) -> PlacedIds
```

**실 배치**
- 복도 수 `nc`: `rooms_y=1`이면 0, 아니면 `ceil(rooms_y/2)`. 실 깊이 `rd=(깊이-nc*복도폭)/rooms_y`.
- 아래에서 위로 `[실, 복도, 실]`을 반복하고, 홀수로 남는 마지막 줄은 `[복도, 실]`이다. 모든 실이 복도에 닿는다.
- 실의 가로와 세로는 2,500 mm 이상이어야 한다. 아니면 계산된 치수를 넣어 Err를 낸다.
- 실 이름은 용도로 짓는다: `사무실 S1`, `클린룸 N2`, `서버실 S1`, `병실 N1`, `복도`, `기계실 1`. 모든 실과 복도를 `Kind::Room`으로 만든다. 모두 `infer_room_usage_known`이 알아보는 이름이다.
- 실 문은 그 실의 복도 쪽 벽 중앙에 둔다. 기계실 문은 폭 1,200 mm, 중심은 기계실 시작 x+2,600이다.
- 외벽 주 출입문은 `floor(rooms_x/2)`번째 베이에서 기계실이 아닌 부분의 중앙에 둔다. 지금은 `rooms_x`가 짝수면 칸막이 위에 놓인다.

**구역(AHU)과 기계실**
- 구역 수를 1부터 `rooms_x`까지 늘려, 모든 구역이 18,000 CMH 이하이고 3,000 m2 이하인 첫 값을 쓴다. 베이는 앞 구역부터 하나씩 더 나눈다. 마지막까지 안 되면 수치를 넣어 Err를 낸다.
- 구역의 첫 남측 실에 기계실을 둔다. 베이 폭이 6,500 이상이면 서쪽 4,000 mm를 벽으로 나누고, 4,000~6,500이면 베이 전체를 쓴다. 4,000 미만이면 다음 베이와 합치고, 합칠 베이가 없으면 Err다.
- 좌표(X = 기계실 시작 x):
  - AHU 중심 `(X+2000, 2200)`, 폭 2,600, 높이 1,600, 깊이 `풍량/9000/1.2 m`를 50 mm 단위로 올림, 900~3,000.
  - 입상 y는 `rd-600`, x는 소화 `X+500`, 냉수 공급 `X+900`, 환수 `X+1200`, 배수 `X+1500`. 스텁은 서쪽으로 200 mm 뻗는다.
  - 분전반 중심 `(X+기계실폭-250, rd-1800)`, w 250, d 600.
- `rd`가 `2200 + AHU깊이/2 + 900`보다 작으면 Err다.
- 소화 구역은 공조 구역을 순서대로 묶어 3,000 m2를 넘지 않게 하고, 소화 구역마다 입상 하나를 둔다.

**기구**
- 헤드: 모든 실(기계실, 복도 포함)에 `nx=ceil(w/2970)`, `ny=ceil(d/2970)` 등간격으로 놓는다.
- 디퓨저: 기계실을 뺀 모든 실에 놓는다. 필요 풍량은 `hvacload`의 실 계산을 순수 함수로 공개해 쓴다. 필요 개수는 `n=ceil(필요 풍량/개당 풍량)`이다.
  - 최소 격자는 `nx0=max(1,floor(w/간격))`, `ny0=max(1,floor(d/간격))`이다. 복도는 `max(1,round(길이/8000))`과 1이다.
  - `nx>=nx0`, `ny>=ny0`, `nx*ny>=n`인 조합 중 개수가 가장 적은 것을 고른다. 동점이면 칸의 가로세로 비가 1에 가까운 것, 그다음은 `nx`가 작은 것이다.
  - 칸의 한 변이 1,200 mm 미만이면 Err다.
  - 헤드와 x, y 간격이 모두 395 mm 미만이면 옮긴다. 실의 긴 방향으로 +50, -50, +100, -100 순서로 ±900까지, 안 되면 짧은 방향으로 찾는다. 실 경계와는 425 mm 이상 띄운다. 자리가 없으면 문제로 보고한다.
- 조명: 디퓨저마다 하나씩, `(750,0) (-750,0) (0,750) (0,-750)` 다음에 같은 순서로 1,200 mm를 시도한다. 디퓨저 및 다른 조명과 650, 헤드와 395, 실 경계와 425 mm 이상 띄운다. 기계실에는 `(X+폭/2, 0.7*rd)`에 하나를 둔다. 못 놓은 수는 보고한다.

**높이** (H = 층고, Hd = 실제로 쓴 가장 높은 덕트)

| 대상 | 중심 높이 | H=3900, Hd=400 |
|---|---|---|
| 트레이 | H-250 | 3,650 |
| 덕트 | H-400-Hd/2 | 3,300 |
| 소화배관 | H-550-Hd | 2,950 |
| 천장, 디퓨저, 헤드, 조명 C | H-700-Hd | 2,800 |
| 냉온수(기계실 안) | C-200 | 2,600 |
| 응축수 | 150 | 150 |

- `h0`를 400, 350, 300, 250, 200 순서로 시도해 `C>=2400`이 되는 첫 값을 쓴다. 없으면 C가 가장 높은 값을 쓴다.
- `C<2400`이면 경고, `C<2100`이면 심각(`CEILING_LOW`)으로 보고한다.

## A4. 매크로와 명령 (`src/autobim.rs`, `src/planscript.rs`, `src/mcp.rs`)

1. `BimProgramBrief`의 `cfm_per_terminal`을 `cmh_per_terminal`로 바꾸고 `room_usage`(office, cleanroom, datacenter, ward)를 더한다. A 단계의 `from_json`은 옛 키 `cfm_per_terminal`이 있으면 1.699011을 곱해 넣는다.
2. `macro_zone_floor`(431): `plan_level`의 건축 부분만 쓰고 기계실은 만들지 않는다. 값을 조용히 자르는 443, 444, 494줄을 없애고 범위를 벗어나면 Err를 낸다. `rooms_y=1`이면 복도를 만들지 않고 결과 문구에 적는다.
3. `macro_auto_terminals`(627): 실이 없으면 Err다(652-656의 12x8 m 대체 삭제). 이미 디퓨저, 헤드, 조명이 있는 실은 그 종류를 건너뛰고 개수를 알린다. 풍량을 100으로 올리는 682줄도 없앤다. 실이 있으면 기계실을 뺀 필요 풍량 규칙을 그대로 쓴다.
4. `macro_auto_mep_system`(763): A2의 층별 함수를 부른다. AHU, 분전반, 소화 입상이 없으면 만들고 `가정 위치`라고 적는다. 사용자가 만든 요소의 크기와 위치는 바꾸지 않는다(795-806 삭제).
5. `macro_auto_sleeves`는 출처와 마지막 작성 상태가 확인된 자동 표식만 갱신한다. 벽·설비가 사라지거나 위치가 50 mm 넘게 어긋나면 기존 자동 표식을 지우고 현재 교점에 필요한 표식을 만든다. 사용자가 옮기거나 표기·문자를 편집한 표식과 출처 불명 표식은 보호한다. 같은 층·벽·계통에서 평면 거리와 실제 단면 사이의 높이 틈이 각각 50 mm 이하일 때만 합치고, 폭·높이·지름은 각각 최댓값을 쓴다. 견적과 BWO 평가도 이 개구부 단위다. `CROSSING` 뒤 자동 표식이 해당 벽을 통과하는 조각을 가리켜야 한다.
6. `macro_multi_story_shaft`(856): 서명은 유지한다. 가짜 디퓨저, 펌프, 분전반을 없애고 덕트, 배관, 트레이 스텁만 만든다. 표식 Text 크기 250.0(1048)을 2.5로 고친다.
7. PlanScript: `RISER PIPE`에 `sys=fire|hws|hwr|san|cw|hw`를 받는다(953-964). `AUTO_TERMINALS`(1025-1029)와 MCP `run_auto_bim_macro`(824)는 `cmh`를 받고 `cfm`은 환산한다. 둘 다 주면 오류이고 기본은 250 CMH다. `help_text`(150)도 고친다. `AUTOROUTE` 결과 앞부분 문구는 유지하고 미도달, 막힘 수를 뒤에 붙인다.

## A5. 파이프라인 (`run_offline_rule_pipeline`, autobim.rs:1310)

다음 순서로 다시 쓴다.

1. 모든 층의 `plan_level`을 먼저 실행한다. 하나라도 Err면 프로젝트를 건드리지 않고 `AutoBimStage::Failed`, `passed=false`와 문제 목록을 돌려준다.
2. `prepare_levels(proj, 시작층, 층수, 층고) -> Result`: 요소가 없는 프로젝트면 층을 새로 쌓고 `make_default_views`를 다시 부른다. 요소가 있으면 대상 층이 비어 있고 층고가 같을 때만 진행한다. 위에 요소가 있는 층의 높이가 바뀌게 되면 Err다.
3. 층마다 `apply_level_plan`, 덕트, 소화, 냉온수, 트레이.
4. 입상 스텁. 모든 대상 층에서 같은 x, y에 놓는다. 공급원은 최하층 아래로 가정하고, 각 층의 관경은 그 층부터 위층까지의 합으로 정한다. 2층 이상이면 위층마다 `BWO-SLAB` Text(크기 2.5)를 하나씩 둔다.
5. tie-in, 그다음 슬리브를 마지막에 한 번.
6. 채점.

- `auto_size_and_trim_trays`(1271-1307)와 그 호출, `AUTOSIZE DUCT` 호출, 마지막 관경 재조정, `auto_resolve_crossings` 호출을 지운다.
- 각 단계의 Err, 미도달, 막힘은 `PipelineIssue{stage, level, message, critical}`로 모아 `AutoBimResult.issues`, trace, 요약에 넣는다. 심각한 문제가 있으면 `passed=false`이고, `accepted: true` 고정도 없앤다.
- `include_duct=false`면 AHU, 디퓨저, 냉온수를 만들지 않는다. `include_pipe=false`면 헤드와 배관을 만들지 않는다. `include_tray=false`여도 조명과 분전반은 만든다.

## A6. 기존 점검의 최소 수정 (`src/bimcheck.rs`)

- 게이트 2(369): `Light`를 연결 대상에 더한다. 길이 300 mm 이하이고 note가 `RISER `로 시작하는 요소는 한쪽 끝이 닿으면 연결로 본다. 바깥 끝 개수는 요약에 `모델 밖 연결 n개, 확인 안 함`으로 쓴다. 양쪽 다 닿지 않으면 지금처럼 고립 결함이다.
- 게이트 3(560): 참조 장애물은 절대 높이다. 요소 높이에 층 elev를 더해 비교한다.

## A7. A부 시험

| 시험 | 손계산 기댓값 |
|---|---|
| 나무 경로: 시작 (0,0), 대상 (2000/6000/10000, 3000) 각 550 CMH | 4조각, 총 13,000 mm(옛 방식 5+9+13=27 m). 누적 1650, 1650, 1100, 550 |
| 위 조각의 크기(h0=400) | 400x250, 400x250, 350x200, 200x200. 유속 4.58, 4.58, 4.37, 3.82 m/s |
| 24 m 직선과 x 9,500~10,000 상자 | 충돌(16점 표본은 9,000과 10,500만 봐서 놓침) |
| 24 m 직선과 x 9,100~9,600 상자 | 충돌(32점 표본은 9,000과 9,750만 봐서 놓침) |
| 평행 덕트 y=2200 폭 1500, y=2310 폭 250 | 간격 110 < 925이므로 후보 탈락 |
| 하류 헤드 1, 3, 5, 10, 20, 40, 66개 | DN25, 32, 40, 50, 65, 80, 100 |
| 131.9 LPM | DN65(0.66 m/s, 107 Pa/m). DN50은 383 Pa/m로 초과 |
| 트레이 27.7, 90.8, 135, 151.4, 160 m | 0.91, 3.00, 4.46, 5.00, 5.28% |
| 분전반 2개에 각 100 m | 각각 3.30%(합산 6.60%가 아님) |
| 8.0x6.8 m 사무실, H=3.9 | 필요 1,608.1 CMH, 550짜리 3개(3x1), 1,650 CMH |
| 4.0x6.8 m 사무실 | 필요 815.3 CMH, 2개(1x2) |
| 24x2.4 m 복도 | 필요 1,454.3 CMH, 3개 |
| 디퓨저 이동 | 8 m 실에서 x 1,333 -> 1,733(+400) |
| 헤드 최대 거리 | 8.0x6.8 실 1,750, 4.0x6.8 실 1,511, 복도 1,794 mm. 모두 2,100 이하 |
| 기본 오피스 실 면적 합 | 27.2+27.2+5*54.4+57.6 = 384.0 m2 = 24x16 |
| AHU 깊이, 11,000 CMH | 1,018.5 -> 1,050 mm |
| 24x16 m, rooms_y=6, 복도 2,400 | 실 깊이 1,467 mm로 Err, 요소 0개 |
| 층고 3,300 / 3,000 | Hd 350, C 2,250 경고 / C 1,950 심각 |
| 3층, 층고 3,300 | elev 0, 3300, 6600 |
| 3층 냉수 입상(층당 129.5 LPM) | 1층 388.5 -> DN80, 2층 259.0 -> DN80, 3층 129.5 -> DN65 |
| 샤프트 매크로 | Equip 0, Panel 0, Terminal 0, Text 크기 2.5 |
| 슬리브 두 번 실행 | 개수 같음. 배관을 지우고 다시 실행하면 그 표식만 사라지고, 손으로 쓴 `BWO` 글자는 남음 |
| 태그 | `EQ=5`는 None, `Q=1650CMH`는 1650. 교차 회피 후 조각에도 태그 유지 |

모든 프리셋과 80x50 m(8x2)에 공통 불변 조건 시험을 둔다.
- 분기점에서 자식 수요의 합은 부모 수요와 같다. 덕트 단면은 하류로 갈수록 커지지 않는다.
- 미도달 0, 막힘 0.
- 평행 구간 간격 조건 만족.
- 디퓨저, 헤드, 조명이 서로 겹치지 않음.
- 각 실의 설치 풍량이 필요 풍량 이상(기계실 제외).

**잘못된 동작을 담은 기존 시험**
- `autobim.rs` `offline_autonomous_loop_and_rollback_guard`(2455), `multi_story_shaft_loop_achieves_grade_a`(2502): 95점 이상 단언을 지우고 수량, 문제 0건, 층 높이를 확인한다. 뒤의 것은 이름도 바꾼다.
- `autobim.rs` `delivery_report_states_assumptions_and_issues_no_pass`(2604): `오피스로 계산`은 이제 이름 없는 실을 하나 넣어야 나온다. 그렇게 고친다.
- `mepeng.rs` `cable_tray_fill_over_60_warning`: 분전반이 없으므로 `panel_id=None`을 함께 확인한다.
- `autobim.rs` `four_deterministic_macros_generate_elements`(2441)와 `autoroute.rs`의 기존 시험은 통과해야 한다.

## A8. A부 인수

1. `cargo test` 전체 통과, 데스크톱 release와 wasm32 빌드 경고 0건.
2. 기본 오피스를 실행하고 `model.planbom`을 `--mcp-sandbox`로 열어 `evaluate_bim_gates`를 부른다. `MEP_*`, 충돌, `DUCT_OVER_LIMIT`, `TRAY_*`, `PIPE_HYDRONIC_OVER`, `BWO_MISSING_SLEEVE` 결함이 0건이어야 한다. **총점은 인수 기준이 아니다.**
3. 아래 수량을 확인한다(길이 허용 오차 1%). 같은 규칙으로 만든 별도 시제품의 값이다. 이 시제품 모델을 현재 release 실행 파일로 채점했을 때 표의 5종과 80x50 m 모두 충돌과 덕트 결함이 0건이었다.

| 프리셋 | 디퓨저/풍량 | AHU | 헤드 | 덕트 | 소화배관 | 트레이 |
|---|---|---|---|---|---|---|
| Office | 20 / 11,000 | 1 | 66 | 69.3 m, 24개 | 154.4 m, 71개 | 105.9 m, 30개 |
| Remodel | 14 / 6,300 | 1 | 39 | 49.8 m, 18개 | 89.0 m, 43개 | 없음 |
| Cleanroom | 40 / 36,000 | 4 | 106 | 137.2 m, 60개 | 252.2 m, 112개 | 130.7 m, 84개 |
| DataCenter | 79 / 51,350 | 3 | 92 | 188.2 m, 94개 | 221.7 m, 97개 | 240.6 m, 112개 |
| Hospital | 25 / 13,750 | 1 | 66 | 95.1 m, 31개 | 154.4 m, 71개 | 98.9 m, 35개 |

손계산 확인(Office):
- 덕트는 세로 간선 x=6000이다. 간선 10,900 + 시작점 연결 4,000 + y=3400 가지 17,067 + y=12600 가지 21,333 + 복도 16,000 = 69,300 mm. 최대 크기는 1000x400(7.64 m/s)이다.
- 소화는 가로 간선 y=8000이다. 1,800 + 22,167 + 북측 9 x 6,867 + 남측 10 x 6,867 = 154,433 mm. 관경 개수는 DN25 38, DN32 19, DN50 1, DN65 1, DN80 3, DN100 9다.

4. 80x50 m, 8x2: 디퓨저 186개, AHU 8대, 헤드 675개, 소화 간선 3개.
5. `{"levels":3,"floor_height_mm":3300}`: 층 높이, 입상 정렬, 층마다 분전반과 트레이가 모두 있는지 확인한다. 지금은 위층 트레이가 지워진다.

---

# B부. 입력과 점수

## B1. 브리프 입력 (`src/brief.rs` 신규)

- `BriefInput`: 모든 필드가 Option이고 `deny_unknown_fields`를 쓴다. 추가 필드는 `preset`, `base`(new/current), `cmh_per_terminal`, `cfm_per_terminal`, `room_usage`, `fire_supply_mpa`다.
- `ResolvedBrief{brief, explicit, notes, unparsed}`, `BriefError{problems: Vec<String>}`. 함수는 `parse_brief_bytes`, `parse_brief_text`, `brief_from_value`다.
- `BimProgramBrief`에서 `Deserialize`를 뗀다. `ExternalObstacle`과 `TieInPoint`에는 `deny_unknown_fields`를 붙인다. 기존 `parse_brief_text`(autobim.rs:310)와 `from_json`은 새 모듈로 옮긴다.

**거부 규칙.** 문제는 하나씩이 아니라 모두 모아 한 번에 알린다.
- UTF-16, 빈 파일, `[`나 `"`로 시작하는 JSON, 문법 오류(줄과 열 표시), 모르는 키(가능한 키 목록 표시), 없는 프리셋 이름(5종 표시), `cfm`과 `cmh`를 함께 준 경우. UTF-8 BOM은 허용한다.
- `{}`는 기본 오피스다. `null`은 주지 않은 것과 같고, `budget_krw: null`만 예산 없음이다. JSON 안의 `natural_text`는 메모로만 쓰고 해석하지 않는다.
- 프리셋의 치수, 층수, 실 수, 포함 계통 등 모델 조건을 바꾸고 예산을 주지 않으면 기본 예산을 해제하고 notes에 적는다. 이름, 메모, 목표 점수, 급수압, 밑그림 경로만 변경해도 예산은 유지된다.

| 값 | 범위 |
|---|---|
| 폭, 깊이 | 4,000~200,000 mm |
| 층고 | 3,000~12,000 mm |
| rooms_x / rooms_y | 1~10 / 1~8 |
| 복도 | 0 또는 1,000~6,000. 복도 폭 합계는 깊이의 45% 이하. rooms_y=1인데 직접 주면 거부 |
| 디퓨저 간격 | 1,000~10,000 mm |
| 디퓨저 풍량 | 50~5,000 CMH(환산 후) |
| 층수 / 시작 층 | 1~50 / 0~49 |
| 예산, 목표 점수, 급수압 | 0 초과 1e13 이하, 1~100, 0.1~2.0 MPa |
| 규모 | 연면적 40,000 m2 이하, 계획 디퓨저 2,000개 이하 |
| 장애물 | 유한한 값, min<max, 있는 층 |

마지막으로 `plan_level`을 불러 그 Err도 같은 목록에 넣는다.

**문장 해석.** 숫자 하나는 한 번만 쓴다. 곱셈 기호, 전각 문자, 천 단위 쉼표를 먼저 정규화한다.
- `AxB`에 단위가 있으면 크기다. 뒤에 실, 구획, 칸, 존, 병동이 오거나 크기가 이미 정해졌고 둘 다 10 이하면 격자다. 둘 다 1,000 이상이면 mm다. `8x6`만 있으면 모호하므로 거부한다.
- `지상 3층`, `3층 오피스`, `3층 규모`는 층수다. `3층에`는 시작 층인지 층수인지 모호하므로 거부한다.
- 층고, 복도, 간격, 예산(억/천만/백만/만), CFM/CMH, 급수압, 목표, 이름은 같은 절에서 가장 가까운 숫자를 쓴다. 길이가 100 미만이면 m로 본다.
- 프리셋 단어는 클린룸, 리모델링, 데이터센터, 병원/병동, 오피스만 쓴다. 두 가지가 나오면 거부한다.
- 해석하지 못한 조각은 `unparsed`에 담아 화면과 보고서에 보인다.

## B2. 참조 파일

- `load_references(&ResolvedBrief, base_dir)`는 데스크톱 전용이고 상대 경로는 브리프 파일 기준이다. wasm에서 경로가 오면 지원하지 않는다고 거부한다.
- `underlay_path`: `cad::load_bytes`(cad/mod.rs:473)로 읽어 언더레이로 연결만 한다. 벽을 만들거나 회피에 쓰지 않는다고 notes에 적는다. `raster_png_path`는 거부한다.
- `ref_ifc_path`: 새 함수 `openbim::import_ifc_solids(text) -> IfcSolids{boxes, unreadable}`을 쓴다. 실제 압출 형상만 절대 상자로 돌려주고 못 읽은 수를 센다. 상자가 0개면 거부한다. 기존 `import_ifc`는 형상이 없으면 고정 크기를 지어내므로 쓰지 않는다. 벽은 관통 대상이라 장애물에서 뺀다.
- `external_obstacles`는 높이가 없으므로 그 층 바닥부터 위층 바닥까지로 만든다.
- 만든 상자 목록 하나를 경로(A2)와 게이트 3이 함께 쓴다. `obstacle_boxes_for_level`(autobim.rs:277)은 호출부가 없으니 지운다.
- Remodel 프리셋의 가짜 경로(205-207)는 `None`으로 바꾼다.

## B3. 채점 (`src/bimcheck.rs`)

`CheckBasis`: `Model`, `Assumed`(둘 다 인정 1.0), `NotEvaluated`(0점, 분모에 남음), `NotApplicable`(분모에서 제외).
`CheckScore{code, title, weight, basis, ratio, score, reason}`.
`GateInput{proj, cfg, obstacles, levels, brief: Option<&ResolvedBrief>, issues}`를 받는 `evaluate_gates`를 만든다. 기존 `evaluate_bim_gates`와 `evaluate_bim_gates_with_obstacles`는 이를 부르는 얇은 함수로 남긴다.

`품질 점수 = 100 * 합(배점*ratio) / 합(NotApplicable이 아닌 배점)`, `model_basis_pct = 100 * 합(평가한 Model 항목 배점) / 합(NotApplicable이 아닌 배점)`. `attainable_score`는 두지 않는다. 평가한 항목이 없으면 0점, 등급 `-`, 판정 NotEvaluated, 0%다. 등급은 늘 `A (조건부)`처럼 판정과 함께 쓴다.

| 게이트 | 항목 | 배점 | 근거 | ratio |
|---|---|---|---|---|
| G1 | ARCH_GEOM | 6 | Model | 1 - 기존 감점/15 |
| G1 | BRIEF_MATCH | 6 | Model | 맞은 조건/전체 조건(층수, 층고, 외곽, 실 수, 개당 풍량, 포함 계통, tie-in). 문제 목록의 심각 항목은 `PIPELINE_STEP_FAILED`(심각)이고 ratio 0 |
| G2 | CONN | 12 | Model | 1 - (미연결 끝 + 닿지 않는 기구)/(2*구간 수 + 기구 수), 0 아래는 0 |
| G3 | CLASH | 16 | Model | 1 - (충돌에 걸린 길이 + 같은 계통끼리 겹친 길이 + 막힌 수직 연결 길이)/(전체 길이 + 수직 연결 길이). 겹침은 `MEP_STACKED_RUN` |
| G4 | DUCT_VEL | 8 | Model | 기준 안 덕트 길이/전체. 공기가 없는 덕트는 불합격 |
| G4 | AIR_SUPPLY | 8 | Assumed | 합 min(설치, 필요)/합 필요. 기계실 제외를 출력 |
| G5 | PIPE_HYD | 8 | Assumed | Q 태그가 있는 배관 중 합격 길이. Fire 제외 수 표시. 태그가 하나도 없으면 NotEvaluated |
| G6 | TRAY | 4 | Assumed | 충전율과 분전반별 전압강하 합격 비율. 분전반 미연결(`TRAY_NO_PANEL`)은 불합격 |
| G6 | BWO | 4 | Model | 표식 있는 관통/(전체 관통 + 고아 표식) |
| G6 | KEC | 6 | Assumed | 가정값으로 통과한 실제 분전반 수 / (실제 분전반 수 + 부하가 있으나 분전반이 없는 층 수). 실제 분전반이 전혀 없으면 NotEvaluated |
| G7 | IFC_RT | 5 | Model | B5의 일치 비율 |
| G7 | BUDGET | 5 | Assumed(내장 단가) | 예산 이하 1, 초과분에 비례해 +10%에서 0. 넘으면 심각 |
| G8 | NFPC | 6 | Assumed | 예비 계산 가능 1, 부족 예상 0, 계산 불가 NotEvaluated. `schedule_violations`는 참고로만 출력 |
| G8 | COVERAGE | 6 | Assumed | 실마다 250 mm 이하 칸 중심이 헤드 2,100 mm 안에 드는 비율 |

- 고아 표식은 note가 `BWO wall=#a svc=#b`인데 벽이나 설비가 없는 것만 센다. 슬래브 표식과 손으로 쓴 표식은 세지 않는다.
- 브리프가 제외한 계통은 NotApplicable이고 이유를 적는다. 브리프 없이 채점하면 BRIEF_MATCH와 BUDGET(예산도 없을 때)은 NotApplicable, 요소가 없는 항목은 NotEvaluated다. `include_sleeves=false`인 층의 BWO는 해당 없음으로 두고 관통 수는 근거에만 남긴다. 벽 슬리브·내화 충전은 견적과 예산에서 함께 제외한다.
- 채점은 대상 층만 한다. 브리프가 없으면 전 층이다.
- 기존 `GateScore`와 `BimScorecard` 필드는 유지하고 `checks`, `evaluated_weight`, `model_basis_pct`, `verdict`, `verdict_reasons`를 `#[serde(default)]`로 더한다. `all_passed`는 `verdict==Pass`다.
- 결함과 ratio는 맞아야 한다: 항목에 결함이 있으면 ratio < 1, ratio < 1이면 결함이 있다.

**판정 순서**: Fail(심각 문제나 결함(`PIPELINE_STEP_FAILED` 포함) 있음, 또는 평가한 항목이 있고 품질 점수 < 목표) -> NotEvaluated(평가한 항목 없음) -> Incomplete(평가 안 된 항목 있음) -> Conditional(가정 근거 항목 있음) -> Pass.

**합격선 하나로 통일**: `AutoBimConfig.target_score`(1132)를 없애고 `check_cfg.min_pass_score`만 쓴다. `check_cfg_for(&ResolvedBrief)`가 목표와 예산을 넣는다.

**되돌림 장치**(`apply_script_with_rollback_guard`, 1232): 같은 `GateInput`으로 전후를 비교한다. 총점이 내려가거나, 심각 결함이 늘거나, `evaluated_weight`가 줄면 되돌린다.

## B4. CLI (`src/main.rs`, `run_headless_auto_bim_cli_opts` autobim.rs:2032)

- 종료 코드: 0 합격, 1 입력 오류(출력 폴더를 만들지 않음), 2 미달, 3 조건부/미완/평가 안 됨. main.rs의 오류 -> 2 매핑을 1로 바꾼다.
- `--auto-bim` 뒤에 값이 없으면 GUI를 열지 말고 사용법과 함께 1로 끝낸다. 이 모드에서 모르는 `--` 옵션은 stderr에 무시했다고 알린다.
- `build_delivery_package_with_trace`에 브리프를 넘기고, NFPC 계산(1901의 `None`)에 `fire_supply_mpa`를 쓴다.

## B5. IFC 왕복 (`src/openbim.rs`)

- 문과 창 내보내기(450-490)가 호스트 벽을 무시하고 `[dist,0,0]`에 놓는다. `Project::host_frame`(model.rs:885)으로 실제 위치와 방향을 쓴다.
- 가져올 때(1339-1365) `host 0` 대신 같은 층에서 가장 가까운 벽(벽 두께/2+50 mm 이내)을 호스트로 하고 `d`를 다시 계산한다. 없으면 0으로 두고 불일치로 센다.
- IFC_RT는 종류, 층, 위치와 크기(2 mm), 계통, 장비 종류와 이름, 풍량(0.1) 등을 비교한다. 실은 자체 IFC4에서 복원한다. 연결된 관통 표식의 손실은 대상 설비의 불일치에 반영한다.
- 자체 IFC4에서 실제로 저장한 값과 가정값을 구분한다. 일반 외부 IFC의 임의 포트망은 복원하지 않는다.

## B6. 스튜디오와 실행 취소 (`autobim.rs`, `app.rs`, `panels.rs`)

1. `AutoBimUi`(2076)가 `ResolvedBrief`를 갖고 모든 값을 편집 칸으로 보인다. 프리셋 클릭(2195-2205)은 브리프 전체를 넣는다. 문장은 `문장 해석` 버튼을 누를 때만 읽고, `start_run`(2130)과 내보내기(2302)는 문장을 다시 해석하지 않는다. 문제가 있으면 실행 버튼을 막고 모두 보인다. 내보내기는 결과를 만든 브리프를 쓴다.
2. `base` 선택을 둔다. `new`에는 `적용하면 현재 모델 전체가 바뀝니다. 실행 취소할 수 있습니다.`를 표시한다.
3. 실행 취소 항목을 `enum UndoEntry { Elements(Vec<Element>, u64), Whole(Box<Project>, Option<PathBuf>) }`로 바꾼다. 스택을 직접 쓰는 곳을 모두 맞춘다: app.rs 258, 443, 561-600, 859 / plan.rs 940 / cadqty.rs 645 / nwui.rs 1154 / ribbon.rs 391, 877 / mcp.rs 18, 179 및 매크로 실패 복원.
4. `replace_project`(app.rs, `new_project` 바로 아래)의 화면 초기화 부분을 `swap_project`로 떼어 적용과 전체 되돌리기에서 함께 쓴다. 이때는 스택을 비우지 않는다.
5. 적용(panels.rs:1262-1266): `Whole`을 쌓고 `swap_project`를 부른 뒤 `dirty=true`로 둔다. `new` 결과면 `file=None`으로 바꾼다. 지금은 적용 뒤 저장하면 원본 파일을 덮어쓴다.
6. `current`로 실행했는데 실행 시작 뒤 `App.rev`가 달라졌으면 적용을 거부하고 다시 실행하라고 알린다.
7. 결과 표(2336-2351)는 `{:?}` 대신 항목 이름, 근거, 점수/배점, 이유를 보인다.

## B7. MCP (`src/mcp.rs`)

- `run_autonomous_bim`(848): `unwrap_or_default`를 없앤다. `brief`나 `text`가 없거나 잘못되면 `-32602`와 전체 문제 목록을 돌려주고 모델은 그대로 둔다. 모델에 요소가 있는데 `base`가 없으면 거부하고 `new`와 `current`의 차이를 알린다.
- 응답에 `verdict`, `quality_score`, `model_basis_pct`, `issues`, `notes`를 더한다. 기존 키는 유지한다.
- 이 도구, `run_auto_bim_macro`, `create_multi_story_shaft`는 `UndoEntry::Whole`을 써서 층까지 되돌린다.
- 도구 수 33개를 유지하고 설명문만 고친다(1037의 7 gates 문구, `cmh` 인자).

## B8. 문구와 문서

- 보고서 맨 위에 `사용한 입력` 표(값, 직접 입력/프리셋/기본값 구분, 해석 못 한 문구)와 판정 이유를 넣는다. 가정 항목은 `가정값으로 계산`이라고 쓴다.
- 7대 게이트 문구를 고친다: autobim.rs:1082, bimcheck.rs:17, 122, 199, 204, 981, mcp.rs:1037, ribbon.rs:728.
- 프리셋 이름(autobim.rs:61-69): `데이터센터(서버실)`, `병동`, `클린룸`, `리모델링`. 설명문에서 N+1, 이중화, 음압, 청정 급배기, 방화구획, IFC/DWG 회피를 뺀다.
- README 4개 언어의 62, 70, 71, 79, 92~95줄에 해당하는 내용을 새 동작에 맞춘다. 고친 한계는 지우고 새 한계를 쓴다: 가정값으로 계산한 항목이 있어 판정은 조건부, 리턴 덕트 없음, 일부 입상 크기 미평가, 모델 요소가 아닌 수직 연결, AHU 구역 한도, 외부 IFC 포트망 복원 한계. 브리프 키와 범위 표, 종료 코드 0~3 표를 더한다.
- PlanScript `BIMCHECK`(1042-1051)는 판정과 두 숫자(품질 점수, 모델 값으로 확인한 비율)를 함께 출력한다.

## B9. B부 시험

| 시험 | 손계산 기댓값 |
|---|---|
| 배점 합 | 100(Model 57, Assumed 43). 게이트별 12, 12, 16, 16, 8, 14, 10, 12 |
| 모든 ratio=1 | 품질 100, 모델 값 비율 57.0% |
| 예산 없음 / 트레이 제외 / 브리프와 예산 없음 | 모델 값 비율 57/95 = 60.0% / 57/96 = 59.4% / 51/89 = 57.3% (품질은 모두 100) |
| 빈 프로젝트 | 0점, 등급 `-`, 판정 NotEvaluated, 모델 값 비율 0% |
| 기존 `clean_sized_model` | 디퓨저가 덕트 중심 또는 바닥 높이일 때 모두 CONN 1.000, 41/89 = 46.07점, 모델 근거 46.07%. 덕트 전체가 디퓨저보다 아래에 있으면 미연결 |
| 견적 192,823,861, 예산 180,000,000 | +7.12%, ratio 0.288, 5*0.288 = 1.44점 |
| 필요 1,608.1에 1,100 설치 | ratio 0.684, 8*0.684 = 5.47점 |
| 완전히 겹친 10 m 덕트 2개 | CLASH ratio 0.5, 8.0/16 |
| 4.2x4.2 m 실에 중앙 헤드 1개 | 포용 0.785(±0.03). fabspool 방식은 1.0으로 봄 |
| 벽, 문, 급수관, 소화관, 실 각 1개의 IFC 왕복 | 3/5 = 0.6, 3.0/5점 |
| 2층(elev 4000) 덕트 z 2800과 절대 높이 6600~7000 상자 | REF_CLASH. 같은 상자에 1층 덕트는 충돌 없음 |
| `클린룸 28m x 18m 4x2 복도 2800 간격 3200 cfm=800 target=82` | 28,000x18,000, 4x2, 2,800, 3,200, 1,359.2 CMH, 82 |
| `지상 3층 오피스 24x16m 3x2실 층고 3.3m 예산 3억` | 3층, 24,000x16,000, 3x2, 3,300, 300,000,000 |
| `8x6`, `3층에 배치`, `병원 데이터센터` | 각각 거부 |
| `{"widht_mm":1}`, 폭 1,000과 층수 0을 함께 준 JSON | 모르는 키로 거부, 문제 2개를 한 번에 보고 |
| 적용 뒤 실행 취소 | 층, 언더레이, 단가, 파일 경로까지 원래대로 |
| 되돌림 장치 | 디퓨저를 모두 지우는 스크립트는 거부 |

**고칠 기존 시험**: bimcheck.rs의 `gate_weights_sum_to_100`(1033, 새 항목 기준), `empty_project_scores_high_and_passes`(1039, 0점), `scorecard_json_roundtrip`(1073, 게이트 8개), `digest_and_markdown`(1085, 제목 문구), `clean_sized_model_achieves_grade_a`(1127, 46.07). autobim.rs의 `brief_json_and_natural_text_roundtrip`(2425)은 새 모듈로 옮기고 1,359.2 CMH를 확인한다. 옛 7게이트 채점표 JSON이 읽히는지 보는 시험도 추가한다.

## B10. B부 인수

모두 새 임시 폴더에서 실행한다.

1. 빈 JSON `{}`: 파일 17개(납품 16종과 zip), 판정 `조건부`, 종료 코드 3. IFC_RT를 뺀 모든 항목의 ratio가 1이다. 품질 점수는 `100 - 5*(1-IFC 비율)`과 0.1 이내로 같다.
2. `{"target_score":100}`: `미달`, 종료 코드 2.
3. `{"budget_krw":100000000}`: 예산 초과 심각 결함, 종료 코드 2.
4. 모르는 키, 폭 1,000, 없는 프리셋, 깨진 JSON, 없는 참조 파일: 종료 코드 1, 출력 폴더 없음, 모든 문제 출력.
5. 프리셋 5종: A8의 수량과 같고 `issues`에 심각 항목이 없다. 이름과 보고서에 N+1, 음압 문구가 없다.
6. `--mcp-sandbox --allow-write`: 요소가 있는 모델에 `base` 없이 부르면 거부된다. `new`로 부른 뒤 `undo`하면 요소와 층이 모두 돌아온다.
7. 스튜디오: 프리셋별로 실행, 적용, 실행 취소, 저장을 확인한다. 적용 뒤 저장은 새 파일 이름을 묻고 원본은 그대로여야 한다.
8. 기존 `.pbom` 파일과 예제 프로젝트가 열리고 수동 덕트, 배관, 트레이 작도가 그대로 동작한다. `cargo test` 통과, 데스크톱과 wasm32 경고 0건.

완료 보고에는 바꾼 파일, 시험 수, 위 실행의 실제 출력(점수, 판정, 종료 코드)을 적는다. 기댓값과 다르면 시험을 맞추지 말고 차이와 원인을 보고한다.