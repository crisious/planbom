# Builds the web version of PlanBOM into one file: web\PlanBOM.html
# The page works offline: open it by double-click, or put it on any web server.
#
# Needs (once):
#   rustup target add wasm32-unknown-unknown
#   cargo install wasm-bindgen-cli --version 0.2.130
#
# Run from anywhere:  powershell -ExecutionPolicy Bypass -File web\build-web.ps1
param([string]$WasmBindgen = "wasm-bindgen")

$ErrorActionPreference = "Stop"
$web = $PSScriptRoot
$app = Split-Path -Parent $web
Push-Location $app
# Rust keeps the source paths of the libraries it builds inside the program
# (for error messages). Write "~" for this computer's home folder so the page
# does not carry the local user name.
$oldFlags = $env:CARGO_ENCODED_RUSTFLAGS
$env:CARGO_ENCODED_RUSTFLAGS = "--remap-path-prefix=$HOME=~"
try {
    cargo build --profile web --target wasm32-unknown-unknown
    if ($LASTEXITCODE -ne 0) { throw "cargo build failed" }

    $pkg = Join-Path $app "target\web-pkg"
    & $WasmBindgen "target\wasm32-unknown-unknown\web\bom_like_plan.wasm" --out-dir $pkg --target no-modules --no-typescript
    if ($LASTEXITCODE -ne 0) { throw "wasm-bindgen failed" }

    # gzip + base64 the program so the page is a single file
    $wasm = [IO.File]::ReadAllBytes((Join-Path $pkg "bom_like_plan_bg.wasm"))
    $ms = New-Object IO.MemoryStream
    $gz = New-Object IO.Compression.GZipStream($ms, [IO.Compression.CompressionMode]::Compress)
    $gz.Write($wasm, 0, $wasm.Length)
    $gz.Close()
    $b64 = [Convert]::ToBase64String($ms.ToArray())

    $glue = [IO.File]::ReadAllText((Join-Path $pkg "bom_like_plan.js"))
    $tpl = [IO.File]::ReadAllText((Join-Path $web "template.html"))
    $html = $tpl.Replace("/*@@GLUE@@*/", $glue).Replace("@@WASM@@", $b64)
    $out = Join-Path $web "PlanBOM.html"
    [IO.File]::WriteAllText($out, $html, (New-Object Text.UTF8Encoding($false)))
    "{0}  ({1:N1} MB)" -f $out, ((Get-Item $out).Length / 1MB)
}
finally {
    $env:CARGO_ENCODED_RUSTFLAGS = $oldFlags
    Pop-Location
}
