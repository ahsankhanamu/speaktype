<#
.SYNOPSIS
    Turn a fully downloaded SpeakType model (.bin.part) into the usable .bin.

.DESCRIPTION
    For each ggml-<model>.bin.part in %APPDATA%\speaktype\models (or just -Model):
      1. the size must equal the expected size (.expected or .parts.json "total");
      2. the file's SHA-256 must match the official hash Hugging Face publishes
         for that file (ggerganov/whisper.cpp); skipped with -Offline or when
         the API can't be reached, leaving the size check alone;
    then the .part is renamed to .bin and .parts.json / .expected are removed.
    Anything incomplete or mismatched is left untouched.

.EXAMPLE
    powershell -ExecutionPolicy Bypass -File finish-model-download.ps1
    powershell -ExecutionPolicy Bypass -File finish-model-download.ps1 -Model base
#>
param(
    [string]$Model,
    [string]$ModelsDir = (Join-Path $env:APPDATA 'speaktype\models'),
    [switch]$Offline
)
$ErrorActionPreference = 'Stop'

# Official SHA-256 per file name. The ETag the app stores is the CDN's object
# id (Xet), not a content hash, so it can't be used for this.
$official = @{}
if (-not $Offline) {
    try {
        $tree = Invoke-RestMethod -UseBasicParsing -TimeoutSec 20 `
            'https://huggingface.co/api/models/ggerganov/whisper.cpp/tree/main'
        foreach ($f in $tree) { if ($f.lfs.oid) { $official[$f.path] = "$($f.lfs.oid)".ToLower() } }
    } catch {
        Write-Warning "Couldn't reach Hugging Face for the official hashes; checking sizes only"
    }
}

$filter = if ($Model) { "ggml-$Model.bin.part" } else { 'ggml-*.bin.part' }
$parts = Get-ChildItem -LiteralPath $ModelsDir -Filter $filter -File -ErrorAction SilentlyContinue
if (-not $parts) { Write-Host "No $filter in $ModelsDir"; exit 0 }

$failed = 0
foreach ($part in $parts) {
    $base = $part.FullName -replace '\.bin\.part$', ''
    $name = Split-Path $base -Leaf
    $bin = "$base.bin"
    $partsJson = "$base.parts.json"
    $expectedFile = "$base.expected"

    $expected = 0L
    $sha = $official["$name.bin"]
    if (Test-Path -LiteralPath $partsJson) {
        $state = Get-Content -LiteralPath $partsJson -Raw | ConvertFrom-Json
        if ($state.total) { $expected = [int64]$state.total }
    }
    if ($expected -eq 0 -and (Test-Path -LiteralPath $expectedFile)) {
        $expected = [int64](Get-Content -LiteralPath $expectedFile -Raw).Trim()
    }

    if ($expected -le 0) { Write-Warning "${name}: expected size unknown; skipped"; $failed++; continue }
    if ($part.Length -ne $expected) {
        Write-Warning "${name}: $($part.Length) of $expected bytes; not finished, skipped"; $failed++; continue
    }
    if (Test-Path -LiteralPath $bin) { Write-Warning "${name}: $bin already exists; skipped"; $failed++; continue }

    if ($sha) {
        Write-Host "${name}: checking SHA-256..."
        $actual = (Get-FileHash -LiteralPath $part.FullName -Algorithm SHA256).Hash.ToLower()
        if ($actual -ne $sha) {
            Write-Warning "${name}: SHA-256 mismatch (got $actual, expected $sha); the download is corrupt, skipped"
            $failed++; continue
        }
    } else {
        Write-Host "${name}: no official SHA-256 available; size matches"
    }

    Move-Item -LiteralPath $part.FullName -Destination $bin
    Remove-Item -LiteralPath $partsJson, $expectedFile -ErrorAction SilentlyContinue
    Write-Host "${name}: ready -> $bin"
}
exit $failed
