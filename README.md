# planbom
건축 설계 BOM 측정 프로그램

평면도에 덕트·배관·전기 설비를 그리고, 그린 만큼 물량표(BOM)와 금액을 바로 뽑아 주는 도구입니다.

![PlanBOM 화면](docs/screenshot.png)

## 바로 써 보기
- **웹 버전**: [`web/PlanBOM.html`](web/PlanBOM.html) 파일을 내려받아(Download raw file) 두 번 클릭하면 브라우저에서 열립니다. 설치나 인터넷 연결이 필요 없습니다.
- **Windows 프로그램**: 아래 "직접 빌드"로 만듭니다.

## 주요 기능
- 리본 메뉴, 속성 창, 프로젝트 탐색기, 3D 뷰와 평면 뷰 나란히 보기
- 벽·문·창·기둥, 덕트·배관·케이블 트레이·조명·장비 그리기, 치수와 측정
- DWG/DXF 도면을 바탕에 깔고 그 위에 그리기
- 물량표(BOM)·덕트·배관·피팅 집계표, 단가와 금액, CSV 내보내기
- **BOM 초안**: 기본은 AI 없이, 지금까지 그린 모델로 행거·보온재·댐퍼·밸브 같은 부자재와 단가까지 넣어 자동으로 작성
  - AI(Anthropic Claude) 초안은 선택 사항입니다. 환경 설정에서 켜고 API 키를 넣은 뒤 '설정 완료 (연결 확인)'를 누르면 쓸 수 있습니다. 보내는 것은 품목·규격·수량 요약뿐이고, 키는 원할 때만 이 컴퓨터에 저장됩니다.
- 부품 모델링: 치수로 만드는 3D 부품, STL/OBJ/glTF 내보내기
- 시작 화면, 한국어/English 전환

## 직접 빌드
[Rust](https://rustup.rs)가 필요합니다.

```
cargo build --release
target\release\bom_like_plan.exe
```

웹 버전을 다시 만드는 방법은 [`web/README.md`](web/README.md)에 있습니다.

## 글꼴
나눔고딕(NanumGothic)을 SIL Open Font License 1.1에 따라 함께 배포합니다 ([`assets/fonts/OFL.txt`](assets/fonts/OFL.txt)).
