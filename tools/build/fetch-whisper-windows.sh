#!/usr/bin/env bash
# Fetch the prebuilt whisper.cpp server for Windows x64 and lay it out where the
# Tauri bundle expects it (see apps/widget/src-tauri/tauri.windows.conf.json):
#   binaries/whisper-server-x86_64-pc-windows-msvc.exe   (Tauri sidecar)
#   binaries/windows/*.dll                               (installed beside it)
# The release is pinned by tag and SHA-256. The DLLs need the VC++ 2015-2022
# runtime (MSVCP140, VCRUNTIME140, VCOMP140) on the target machine.
set -euo pipefail

TAG="${WHISPER_TAG:-b5907}"
SHA256="${WHISPER_SHA256:-ecca07b277d943e9b9f4712856a144b857271a6b333104e511e1988e80db582b}"
URL="https://github.com/ggml-org/whisper.cpp/releases/download/$TAG/whisper-bin-x64.zip"

ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
BIN="$ROOT/apps/widget/src-tauri/binaries"
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT

echo "→ whisper.cpp $TAG (Windows x64)"
curl -fsSL "$URL" -o "$TMP/whisper.zip"
echo "$SHA256  $TMP/whisper.zip" | sha256sum -c --quiet
unzip -q "$TMP/whisper.zip" -d "$TMP/x"
R="$TMP/x/Release"

mkdir -p "$BIN/windows"
rm -f "$BIN/windows/"*.dll
cp "$R/whisper-server.exe" "$BIN/whisper-server-x86_64-pc-windows-msvc.exe"
# whisper + ggml, and every CPU backend: ggml picks the best one at runtime.
cp "$R/whisper.dll" "$R/ggml.dll" "$R/ggml-base.dll" "$R"/ggml-cpu-*.dll "$BIN/windows/"
echo "✓ $(ls "$BIN/windows" | wc -l) DLLs + whisper-server.exe in $BIN"
