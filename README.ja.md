# PlanBOM

[한국어](README.md) · [English](README.en.md) · [中文](README.zh-CN.md) · **日本語**

**建築・機械・電気設備（MEP）の 2D 平面・3D 作図および部品表（BOM）積算ツール**

平面図と 3D ビューを並べて見ながら壁体・ダクト・配管・電気設備を作図すると、描いたモデルから直ちに部品表（BOM）や副資材・金額集計を算出できる設計支援プログラムです。インストール不要でブラウザからすぐ開ける単一 HTML ウェブ版と、Direct3D 12 ベースの Windows ネイティブアプリの両方に対応しています。

[クイックスタート](#クイックスタート) · [設計と積算フロー](#設計と積算フロー) · [ソースからのビルド](#ソースからのビルド) · [構成とライセンス](#構成とライセンス)

![PlanBOM の実行画面。上部リボンメニューの下に、左側のプロパティ・プロジェクトブラウザ、中央の 3D 等角設備ビュー、右側の 1 階 HVAC 平面図が並んでいます。](docs/screenshot.png)

## クイックスタート

- **ブラウザ単一ファイル実行（インストール不要）**：[`web/PlanBOM.html`](web/PlanBOM.html) ファイルをダウンロード（Download raw file）してダブルクリックするだけで、インターネット接続や専用サーバーなしにブラウザで即座に開けます。
- **Windows デスクトップ実行**：下記の[ソースからのビルド](#ソースからのビルド)手順で、`wgpu`（Direct3D 12、ドライバ互換時は OpenGL へフォールバック）ベースのネイティブ実行ファイルを生成します。

## 設計と積算フロー

1. **図面を下絵として読み込み、建築・設備要素を作図します。** 旧来の CP949 韓国語エンコーディングを含む DWG/DXF 図面を下絵として配置し、リボンメニューやショートカット（`WA` 壁、`DT` ダクト、`PI` 配管、`AT` エアターミナル、`ME` 機器、`DI` 寸法）で壁・ドア・窓・柱およびダクト・配管・ケーブルトレイ・照明を配置します。
2. **平面ビューと 3D ビューを並べて照合し、寸法・部品を検証します。** プロジェクトブラウザとプロパティパネルから階ごとの縮尺・詳細度を切り替えられ、寸法ベースの 3D 部品を直接モデリングして `STL` / `OBJ` / `glTF` 形式でエクスポートできます。
3. **部品表（BOM）と金額集計を自動生成し、CSV 出力します。** デフォルトでは外部 AI 連携なしでも、作図モデルからハンガー・保温材・ダンパー・バルブなどの副資材と単価を含む BOM 草案、ならびにダクト・配管・継手集計表を算出します。

### オプションの AI BOM 草案アシスト

環境設定で AI 草案機能を有効にし、Anthropic Claude API キーを入力して接続を確認すると、品目・規格・数量のサマリーのみをもとに補強された BOM 草案を受け取れます。図面データ全体が送信されることはなく、API キーはユーザーが保存を選択した場合にのみローカル PC に保管されます。

### AI CAD・自動ルーティング・STEP 出力・MCP

- **マルチ AI CLI 連携と作業自動化**：ローカルに導入した Claude・Codex・Antigravity CLI を連携し、役割分担と相互検証を自動化します。
- **`PlanScript` コンソール＆AI 製図コパイロット**：下部コンソールでコマンド実行や手動・配列作図の Echo を確認でき、Text-to-MEP コパイロットで 2D/3D ゴーストプレビューや選択要素コンテキストを活用した設計が可能です。
- **内蔵 MCP サーバー（`--mcp`）**：起動中のデスクトップ GUI へループバックブリッジ接続（`--mcp-standalone` でヘッドレス動作）し、`get_selection`・`select_elements`・`export_planscript`・`export_step` を提供します。
- **板金展開 BOM・自動ルーティング・STEP エクスポート**：ダクト板厚別の展開 BOM、障害物回避の直交自動ルーティング（`ROUTE` / `AUTOROUTE` / `AUTOSIZE`）、純 Rust 実装の ISO 10303-21 `STEP`（`.step`）3D CAD エクスポートにデスクトップ・ウェブ両対応しています。

### Wave 3 拡張機能（積算・OpenBIM・MEP エンジニアリング・図面差分）

- **韓国式 3 分割単価・C3R 積算（`kestimate`）**：材料費／労務費／経費の 3 分割単価、高所割増、保温・塗装・貫通スリーブ同時算出、原価計算書および C3R XML/CSV 出力に対応。
- **OpenBIM `IFC4` 入出力＆`BCF 2.1` 干渉レポート（`openbim`）**：純 Rust による `Qto_*` 数量付き `IFC4`（`.ifc`）往復変換と、オフスクリーン PNG スナップショット内蔵の `BCF 2.1`（`.bcfzip`）出力に対応。
- **水配管・トレイ計算と自動迂回／立管／貫通 BWO（`mepeng`）**：Hazen-Williams 配管計算・管径自動反映、ケーブルトレイ 60% 充填率警告・電圧降下確認、干渉迂回（`AUTOCROSS`）、層間立管（`RISER`）、壁貫通開口（`BWO`）自動検出に対応。
- **PNG 下絵・シンボル認識・リビジョン比較（`revdiff`）**：PNG ラスター下絵のデコードと 2 点縮尺補正、NCC/NMS テンプレートによるシンボル一括配置、新旧プロジェクトの VE 増減比較に対応。

## ソースからのビルド

[Rust](https://rustup.rs) ツールチェーン（Edition 2021）が導入された環境で、リポジトリルートからビルドします。

```powershell
cargo build --release
.\target\release\bom_like_plan.exe
```

WebAssembly ベースの単一ウェブファイル（`web/PlanBOM.html`）を再パッケージ化する手順は [`web/README.md`](web/README.md) にまとまっています。

## 構成とライセンス

- [`src/`](src/)：`eframe` / `egui` リボンインターフェース、2D 平面・3D 等角レンダラー、DWG/DXF パーサー、ルールベースおよび Claude 連携 BOM 積算エンジン
- [`web/`](web/)：WebAssembly バンドルを内蔵したオフライン単一実行ファイル（[`web/PlanBOM.html`](web/PlanBOM.html)）およびウェブパッケージングスクリプト
- [`assets/fonts/`](assets/fonts/)：韓／英 UI 切替（`한/EN`）および図面表記用の NanumGothic フォント — SIL Open Font License 1.1（[`assets/fonts/OFL.txt`](assets/fonts/OFL.txt)）に基づき同梱配布しています。

## Wave 4 自律 BIM 設計・検証機能

- **BIM 自律設計スタジオ**：Claude・Codex・Antigravity の 3 種 CLI と連携した初案作成・欠陥修正・視覚監査の閉ループ UI（オフライン決定的フォールバック対応）
- **7 大 BIM 品質ゲート**：空間整合性・MEP 接続性・3D 干渉・ダクト風速・配管水理・ケーブルトレイ/BWO・IFC4 往復整合性/予算を 0〜100 点で採点
- **PlanScript 高水準マクロ**：`ZONE_FLOOR`、`AUTO_TERMINALS`、`AUTO_MEP_SYSTEM`、`AUTO_SLEEVES`
- **サンドボックス MCP・バッチ CLI**：`--mcp-sandbox <dir>` 隔離ブリッジおよび `--auto-bim <brief.json> --out <dir>` ヘッドレス納品パッケージ 9 種生成

## Wave 5 Grade-A 自律 BIM・納品バンドル機能

- **ベクター PDF 実施設計図面・系統図（`src/pdfplot.rs`）**：純粋 Rust PDF 1.4 ベクターエンジンによる複数ページシート（平面・系統図・一覧表・凡例）出力
- **スプール／消防／耐震積算および C3R（`src/fabspool.rs`, `src/kestimate.rs`）**：定尺分割・継手・スプール番号（`spool-schedule.csv`）、防火ダンパー（FD）・耐震ブレース単価連動
- **NWD/IFC Tie-In・リンク干渉検証**：既存設備障害物回避・Tie-In 自動ルーティングおよび Gate 3 リンクモデル干渉 `0件` 検証
- **Grade-A 多層自律 BIM（`--auto-bim`）**：`AUTOSIZE DUCT`/トレイ電圧降下自動補正、`agent-trace.jsonl` 監査トレース、単一 `delivery-package.zip` バンドル生成

## Wave 6 実施設計図面・エンジニアリング・4D/OpenBIM 高度化

- **純粋 Rust 韓国語ベクター PDF・製作図（`src/pdfplot.rs`, `src/fabspool.rs`）**：韓国語ベクターアウトラインフォールバック、縦横断面図、機械室拡大図、スプールアイソメ図（`spool_iso`）出力
- **27 種内蔵 MCP ツール（`src/mcp.rs`）**：PDF 出力・スプール解析・C3R・IFC4/BCF・Tie-In ルーティング・多層シャフト・差分比較・納品 ZIP の 9 ツールを追加
- **最不利経路エンジニアリング（`src/mepeng.rs`, `src/airflow.rs`）**：ファン静圧（ESP）・ポンプ揚程（TDH）、バランス弁（`BV`/`PICV`）推奨、ダクト NC 簡易騒音評価
- **IFC4 ポート位相・リビジョン VE 増減表（`src/openbim.rs`, `src/revdiff.rs`）**：`IFCDISTRIBUTIONPORT`/`IFCRELCONNECTSPORTS`/`Pset_PlanBOM_MEP` 往復保持および工種別工事費増減（`delta_krw`）算出
- **4D 工程・調達日程および特殊施設プリセット（`src/kestimate.rs`, `src/autobim.rs`）**：`schedule-4d.csv`（日数・人工・スプール先行発注）、`DataCenterN1`/`HospitalClean` プリセット、**13 種＋ZIP** 標準納品バンドル

## Wave 7 エンジニアリング・法規・OpenBIM・3D 可視化拡張

- **熱負荷・内包炭素・TAB 記録表（`hvacload`）**：ASHRAE 室別冷暖房熱負荷（`W/m2`）から `CMH`/`LPM` を自動逆算し、ICE DB 係数による内包炭素（`kgCO2e`）集計および機械設備法 TAB バランシングシート（`tab-balancing-sheet.csv`）を出力します。
- **KEC 232.3.9 分電盤計算＆単線結線図 SLD（`kecpanel`, `pdfplot`）**：幹線・分岐の累積電圧降下判定、`MCCB`/`ELCB` 遮断器（`AT/AF`）・ケーブルサイズ自動選定（`panel-schedule.csv`）、およびベクター PDF 単線結線図（SLD）シートを生成します。
- **NFPC 103 消防水理計算＆Hunter FU/DFU（`nfpc`, `mepeng`）**：最不利末端スプリンクラーの放水圧（`>= 0.1 MPa`）・放水量（`>= 80 L/min`）検証と、衛生器具 `Hunter FU`/`DFU` 同時使用流量（`LPM`）算出に対応しています。
- **COBie 2.4 出力＆BCF 2.1 逆インポート（`openbim`, `ziputil`）**：COBie 2.4 の 8 必須シート（`cobie-2.4.json`）出力および外部 BIM ツールの `.bcfzip` 逆インポート（`import_bcf_zip`）を純 Rust で提供します。
- **3D `Section Box`＆エンジニアリングヒートマップ（`view3d`）**：XYZ クリッピングボックスおよび流速・圧力損失・電圧降下・工事費・内包炭素のカラーヒートマップ表示に対応します。
- **MCP 33 種＆16 種＋ZIP 納品パッケージ（`mcp`, `autobim`）**：内蔵 MCP ツールを計 33 種へ拡張し、`--auto-bim` 実行時に 16 種の納品ファイルと `delivery-package.zip`（16 エントリ）を一括生成します。
