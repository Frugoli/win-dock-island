#!/usr/bin/env bash
# Builds the renderer, serves it on PAGE_PORT and starts headless Chrome with CDP on CDP_PORT.
# Used by anim-frames.mjs and anim-cost.mjs. Ctrl+C stops both.
#
# Env:
#   PAGE_PORT   (default 5288)
#   CDP_PORT    (default 9333)
#   CHROME_BIN  path to chrome / chrome-headless-shell (auto-detected if unset)
#   CHROME_LIBS extra dir for LD_LIBRARY_PATH when system libs (libnss3, libnspr4, libasound2) are missing
#   SKIP_BUILD=1 to reuse the existing dist/
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
PAGE_PORT="${PAGE_PORT:-5288}"
CDP_PORT="${CDP_PORT:-9333}"

if [ -z "${CHROME_BIN:-}" ]; then
  for c in \
    "$HOME"/.cache/ms-playwright/chromium_headless_shell-*/chrome-headless-shell-linux64/chrome-headless-shell \
    "$(command -v google-chrome 2>/dev/null || true)" \
    "$(command -v chromium 2>/dev/null || true)" \
    "$(command -v chromium-browser 2>/dev/null || true)"; do
    if [ -n "$c" ] && [ -x "$c" ]; then CHROME_BIN="$c"; break; fi
  done
fi
if [ -z "${CHROME_BIN:-}" ]; then
  echo "Chrome não encontrado. Rode 'npx playwright install chromium-headless-shell' ou defina CHROME_BIN." >&2
  exit 1
fi

cd "$ROOT"
if [ "${SKIP_BUILD:-0}" != "1" ]; then
  npm run build:renderer
fi

npx vite preview --port "$PAGE_PORT" --strictPort --host 127.0.0.1 &
SERVER_PID=$!

PROFILE_DIR="$(mktemp -d)"
LD_LIBRARY_PATH="${CHROME_LIBS:+$CHROME_LIBS:}${LD_LIBRARY_PATH:-}" \
  "$CHROME_BIN" --headless --no-sandbox --disable-gpu --hide-scrollbars \
  --remote-debugging-port="$CDP_PORT" --user-data-dir="$PROFILE_DIR" about:blank &
CHROME_PID=$!

cleanup() { kill "$SERVER_PID" "$CHROME_PID" 2>/dev/null || true; rm -rf "$PROFILE_DIR"; }
trap cleanup EXIT INT TERM

echo "Página: http://127.0.0.1:$PAGE_PORT/   CDP: 127.0.0.1:$CDP_PORT   (Ctrl+C para parar)"
wait
