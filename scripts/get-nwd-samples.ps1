# Downloads the 12 public NWD sample files listed in docs\nwd-samples\manifest.json
# into nwd-samples\ (next to Cargo.toml; the folder is git-ignored), checks each
# file's SHA-256, and writes the list file that the NWD tests read through NWD_FILES:
#   nwd-samples\files-downloaded-12.txt   one "name|absolute path" per line, no BOM
#
# A file that is already there with the right SHA-256 is not downloaded again.
# A wrong SHA-256 or an address that no longer answers is named and the script
# ends with exit code 1 (the list file is then not written).
#
# Works in Windows PowerShell 5.1 and PowerShell 7. Run from anywhere:
#   powershell -ExecutionPolicy Bypass -File scripts\get-nwd-samples.ps1
# -Dest <folder> puts the files elsewhere; -Manifest <file> reads another manifest.
param([string]$Dest = "", [string]$Manifest = "")

$ErrorActionPreference = "Stop"
$ProgressPreference = "SilentlyContinue"   # the progress bar makes downloads very slow in 5.1
# Windows PowerShell 5.1 may not offer TLS 1.2 by default; GitHub needs it
[Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12

$app = Split-Path -Parent $PSScriptRoot
if ($Dest -eq "") { $Dest = Join-Path $app "nwd-samples" }
$manifestPath = if ($Manifest -ne "") { $Manifest } else { Join-Path $app "docs\nwd-samples\manifest.json" }
$entries = Get-Content -Raw -Encoding UTF8 $manifestPath | ConvertFrom-Json
$public = @($entries | Where-Object { $_.source_url -match '^https?://' })
if ($public.Count -eq 0) { throw "no downloadable entries in $manifestPath" }

New-Item -ItemType Directory -Force $Dest | Out-Null
$Dest = (Resolve-Path $Dest).Path

function Get-Sha256([string]$path) {
    (Get-FileHash -Algorithm SHA256 -LiteralPath $path).Hash.ToLowerInvariant()
}

$failed = @()
$lines = @()
foreach ($e in $public) {
    $target = Join-Path $Dest $e.file
    $want = $e.sha256.ToLowerInvariant()
    if (Test-Path -LiteralPath $target) {
        $have = Get-Sha256 $target
        if ($have -eq $want) {
            "ok (already there)  {0}" -f $e.file
            $lines += "{0}|{1}" -f $e.file, $target
            continue
        }
        $failed += "{0}: the file already in {1} has SHA-256 {2}, expected {3}. Move it away and run again." -f $e.file, $Dest, $have, $want
        continue
    }
    $part = "$target.part"
    try {
        Invoke-WebRequest -UseBasicParsing -Uri $e.source_url -OutFile $part
    } catch {
        if (Test-Path -LiteralPath $part) { Remove-Item -LiteralPath $part -Force }
        $failed += "{0}: download failed from {1} ({2})" -f $e.file, $e.source_url, $_.Exception.Message
        continue
    }
    $have = Get-Sha256 $part
    if ($have -ne $want) {
        Remove-Item -LiteralPath $part -Force
        $failed += "{0}: downloaded from {1} but SHA-256 is {2}, expected {3}. The file at that address has changed." -f $e.file, $e.source_url, $have, $want
        continue
    }
    Move-Item -LiteralPath $part -Destination $target
    "ok (downloaded)     {0}  ({1:N0} bytes)" -f $e.file, (Get-Item -LiteralPath $target).Length
    $lines += "{0}|{1}" -f $e.file, $target
}

if ($failed.Count -gt 0) {
    ""
    "FAILED: {0} of {1} files" -f $failed.Count, $public.Count
    foreach ($f in $failed) { "  $f" }
    exit 1
}

$list = Join-Path $Dest "files-downloaded-12.txt"
[IO.File]::WriteAllText($list, (($lines -join "`n") + "`n"), (New-Object Text.UTF8Encoding($false)))
""
"{0} files checked. NWD_FILES list: {1}" -f $lines.Count, $list
