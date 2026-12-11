#!/bin/bash
set -euo pipefail

AGENTS_DIR="$HOME/Library/LaunchAgents"
UID_NUM="$(id -u)"
# Same label prefix as install_launchd.sh: env ZENO_LAUNCHD_PREFIX > config/runtime.json > "com.zeno".
CODE_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
export ZENO_ROOT="${ZENO_ROOT:-${JARVIS_ROOT:-$CODE_DIR}}"
BACKEND_DIR="${ZENO_BACKEND_DIR:-${JARVIS_BACKEND_DIR:-$CODE_DIR/backend/target/release}}"
PREFIX="$("$BACKEND_DIR/zeno-runtime" launchd-prefix)"

for label in \
  "$PREFIX.watch" \
  "$PREFIX.feishu-events" \
  "$PREFIX.catchup" \
  "$PREFIX.prescreen" \
  "$PREFIX.web"; do
  launchctl bootout "gui/$UID_NUM/$label" 2>/dev/null || true
  rm -f "$AGENTS_DIR/$label.plist"
  echo "Unloaded & removed: $label"
done
