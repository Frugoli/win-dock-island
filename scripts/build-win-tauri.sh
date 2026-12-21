#!/usr/bin/env bash
# Cross-compiles the Windows (Tauri) build from WSL. Usage:
#   bash scripts/build-win-tauri.sh            # release exe + NSIS installer
#   bash scripts/build-win-tauri.sh --debug    # embedded assets + devtools, no installer
#   bash scripts/build-win-tauri.sh --dev      # loads http://localhost:5173 (run `npm run dev:vite`)
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"
[ -f "$HOME/.cargo/env" ] && . "$HOME/.cargo/env"

missing=()
for tool in cargo cargo-xwin lld-link llvm-rc clang-cl makensis; do
  command -v "$tool" >/dev/null 2>&1 || missing+=("$tool")
done
if [ ${#missing[@]} -gt 0 ]; then
  echo "Faltam ferramentas: ${missing[*]}" >&2
  echo "  sudo apt install -y nsis lld llvm clang" >&2
  echo "  (cargo/cargo-xwin: rustup + 'rustup target add x86_64-pc-windows-msvc' + 'cargo install --locked cargo-xwin')" >&2
  echo "Dica: lld-link/llvm-rc/clang-cl vêm do llvm/lld/clang; se só existirem com sufixo (-21), crie links no PATH." >&2
  exit 1
fi

export PATH="$ROOT/scripts/tauri-xbuild/bin:$PATH"
TARGET=x86_64-pc-windows-msvc
case "${1:-}" in
  --dev)   exec cargo xwin build --manifest-path src-tauri/Cargo.toml --target "$TARGET" ;;
  --debug) exec npx tauri build --debug --no-bundle --runner cargo-xwin --target "$TARGET" ;;
  *)       exec npx tauri build --runner cargo-xwin --target "$TARGET" ;;
esac
