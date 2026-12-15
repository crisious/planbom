# PlanBOM 웹 버전 / Web version

- **PlanBOM.html** 하나가 프로그램 전체입니다. 두 번 클릭하면 브라우저(Chrome, Edge, Firefox, Safari 최신판)에서 열립니다. 인터넷 연결이나 설치가 필요 없고, 웹 서버에 그대로 올려도 됩니다.
- `PlanBOM.html#parts` 로 열면 부품 모델링 창이 바로 열립니다.
- 웹에서는 파일 열기가 브라우저의 파일 선택 창으로, 저장·내보내기(프로젝트, CSV, STL/OBJ/glTF, 부품 라이브러리)는 다운로드로 처리됩니다.

- **PlanBOM.html** is the whole program in one file. Double-click it to open it in a current browser; no install or internet needed, and it can be put on any web server as is.
- Open `PlanBOM.html#parts` to start in the part modeller.
- In the browser, opening files uses the browser's file chooser and saving/exporting downloads the file.

다시 만들기 / Rebuild: `powershell -ExecutionPolicy Bypass -File web\build-web.ps1`
(needs `rustup target add wasm32-unknown-unknown` and `cargo install wasm-bindgen-cli --version 0.2.130`)
