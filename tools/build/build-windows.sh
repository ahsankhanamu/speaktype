#!/usr/bin/env bash
# Cross-build the Windows installer from Linux/WSL (no Windows toolchain needed).
#
#   tools/build/build-windows.sh            # NSIS installer
#   tools/build/build-windows.sh --check    # type-check only
#
# Output: apps/widget/src-tauri/target/x86_64-pc-windows-msvc/release/bundle/nsis/SpeakType_<v>_x64-setup.exe
#
# Needs, all user-level (no root):
#   - rustup + target x86_64-pc-windows-msvc, and cargo-xwin (cargo install --locked cargo-xwin);
#     the first run downloads the MSVC CRT + Windows SDK (license accepted via XWIN_ACCEPT_LICENSE).
#   - clang-cl / lld-link / llvm-lib: an LLVM release, e.g. unpacked to ~/.local/llvm (LLVM_BIN).
#   - makensis: `apt install nsis`, or unpack `apt-get download nsis nsis-common` with dpkg -x
#     and point NSISDIR at its usr/share/nsis.
#   - the Tauri CLI 2.x (`npm i -g @tauri-apps/cli@2`, or TAURI=path).
#   - pkg-config answering `ayatana-appindicator3-0.1`: tauri-cli probes for a Linux tray
#     library even when the target is Windows. `apt install libayatana-appindicator3-dev`,
#     or a stub that prints `-L/usr/lib/x86_64-linux-gnu` for that name.
# Native Windows CI builds use the same pieces minus cargo-xwin (see .github/workflows).
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
TAURI_DIR="$ROOT/apps/widget/src-tauri"
TARGET=x86_64-pc-windows-msvc
export PATH="${LLVM_BIN:-$HOME/.local/llvm/bin}:$PATH"
export XWIN_ACCEPT_LICENSE=1

need() { command -v "$1" >/dev/null || { echo "missing: $1 ($2)" >&2; exit 1; }; }
need cargo-xwin "cargo install --locked cargo-xwin"
need clang-cl "LLVM release on PATH or LLVM_BIN"
need lld-link "LLVM release on PATH or LLVM_BIN"
rustup target list --installed | grep -qx "$TARGET" || rustup target add "$TARGET"

[ -f "$TAURI_DIR/binaries/whisper-server-$TARGET.exe" ] || "$ROOT/tools/build/fetch-whisper-windows.sh"

if [ "${1:-}" = "--check" ]; then
    [ -d "$ROOT/apps/widget/webui/dist" ] || npm run build -w apps/widget/webui --prefix "$ROOT"
    cd "$ROOT" && exec cargo xwin check --workspace --all-targets --target "$TARGET"
fi

need makensis "apt install nsis"
TAURI="${TAURI:-$(command -v tauri || true)}"
[ -n "$TAURI" ] || { echo "missing: tauri CLI (npm i -g @tauri-apps/cli@2, or TAURI=path)" >&2; exit 1; }

cd "$TAURI_DIR"
"$TAURI" build --runner cargo-xwin --target "$TARGET" --bundles nsis
ls -1 "$TAURI_DIR/target/$TARGET/release/bundle/nsis/"*-setup.exe
