# PlanBOM 웹 버전 / Web version

- **PlanBOM.html** 하나가 프로그램 전체입니다. 두 번 클릭하면 브라우저(Chrome, Edge, Firefox, Safari 최신판)에서 열립니다. 인터넷 연결이나 설치가 필요 없고, 웹 서버에 그대로 올려도 됩니다.
- `PlanBOM.html#parts` 로 열면 부품 모델링 창이 바로 열립니다.
- 웹에서는 파일 열기가 브라우저의 파일 선택 창으로, 저장·내보내기(프로젝트, 평면 DXF, CSV, STL/OBJ/glTF, 부품 라이브러리)는 다운로드로 처리됩니다.
- Navisworks 모델(NWD·NWC)도 '삽입 > NWD 가져오기'나 창에 끌어다 놓기로 열 수 있습니다. 파일은 컴퓨터 밖으로 나가지 않습니다. 브라우저는 파일 위치를 기억하지 못하므로, 저장한 프로젝트를 다시 열면 NWD 파일을 한 번 더 골라 줘야 합니다 ('링크 설정 > 파일 다시 선택'). 수십 MB가 넘는 큰 모델은 데스크톱 프로그램이 더 빠릅니다.

- **PlanBOM.html** is the whole program in one file. Double-click it to open it in a current browser; no install or internet needed, and it can be put on any web server as is.
- Open `PlanBOM.html#parts` to start in the part modeller.
- In the browser, opening files uses the browser's file chooser and saving/exporting downloads the file.
- Navisworks models (NWD, NWC) open with 'Insert > Import NWD' or by dropping them on the window; the file never leaves the computer. A browser does not remember where a file was, so a saved project asks for its NWD file once more ('Link settings > Pick file again'). Very large models run faster in the desktop program.

다시 만들기 / Rebuild: `powershell -ExecutionPolicy Bypass -File web\build-web.ps1`
(needs `rustup target add wasm32-unknown-unknown` and `cargo install wasm-bindgen-cli --version 0.2.130`)
