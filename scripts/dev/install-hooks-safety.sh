#!/usr/bin/env bash
# B2: running install-hooks.mjs against invalid config files must NOT lose the user's settings.
# Copies fixtures/broken-home to a temp HOME, runs the installer, and compares.
# Usage: bash scripts/dev/install-hooks-safety.sh
set -uo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
FIX="$ROOT/scripts/dev/fixtures/broken-home"
TMP_HOME="$(mktemp -d)"
trap 'rm -rf "$TMP_HOME"' EXIT
cp -r "$FIX/." "$TMP_HOME/"

CLAUDE="$TMP_HOME/.claude/settings.json"
GEMINI="$TMP_HOME/.gemini/config/hooks.json"
CLAUDE_BEFORE="$(cat "$CLAUDE")"
GEMINI_BEFORE="$(cat "$GEMINI")"

HOME="$TMP_HOME" node "$ROOT/collector/install-hooks.mjs"
STATUS=$?
echo "install-hooks exit code: $STATUS"

FAILED=0
check() { if [ "$2" = "1" ]; then echo "PASS  $1"; else echo "FAIL  $1"; FAILED=1; fi; }

# Accepted behaviours for an unparseable file:
#   (a) the file is left untouched (preferred: abort with ok:false), or
#   (b) the original is preserved byte-for-byte in <file>.bak before writing.
preserved() { # $1 file, $2 original content
  if [ "$(cat "$1")" = "$2" ]; then echo 1; return; fi
  if [ -f "$1.bak" ] && [ "$(cat "$1.bak")" = "$2" ]; then echo 1; return; fi
  echo 0
}
check "~/.claude/settings.json inválido preservado (intacto ou em .bak)" "$(preserved "$CLAUDE" "$CLAUDE_BEFORE")"
check "~/.gemini/config/hooks.json inválido preservado (intacto ou em .bak)" "$(preserved "$GEMINI" "$GEMINI_BEFORE")"

# A valid file must keep every existing key and get a .bak.
printf '{\n  "model": "opus",\n  "permissions": { "allow": ["Bash(ls)"] }\n}\n' > "$CLAUDE"
rm -f "$CLAUDE.bak"
HOME="$TMP_HOME" node "$ROOT/collector/install-hooks.mjs" >/dev/null 2>&1
KEYS="$(node -e 'const j=JSON.parse(require("fs").readFileSync(process.argv[1],"utf8")); console.log(Object.keys(j).sort().join(","))' "$CLAUDE" 2>/dev/null)"
check "settings.json válido mantém model e permissions (chaves: $KEYS)" "$([ "$KEYS" = "hooks,model,permissions" ] && echo 1 || echo 0)"
check "settings.json válido ganha .bak" "$([ -f "$CLAUDE.bak" ] && echo 1 || echo 0)"

exit $FAILED
