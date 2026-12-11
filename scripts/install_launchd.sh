#!/bin/bash
set -euo pipefail
# Writes and loads native jobs. --dry-run [OUT_DIR] only generates and validates definitions.
CODE_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
export ZENO_ROOT="${ZENO_ROOT:-${JARVIS_ROOT:-$CODE_DIR}}"
BACKEND_DIR="${ZENO_BACKEND_DIR:-${JARVIS_BACKEND_DIR:-$CODE_DIR/backend/target/release}}"
if [ ! -x "$BACKEND_DIR/zeno-runtime" ]; then
  echo "Build the backend first: cargo build --locked --release --manifest-path $CODE_DIR/backend/Cargo.toml" >&2
  exit 1
fi
DRY_RUN=0
if [ "${1:-}" = "--dry-run" ]; then
  DRY_RUN=1
  AGENTS_DIR="${2:-$(mktemp -d)}"
else
  AGENTS_DIR="$HOME/Library/LaunchAgents"
  mkdir -p "$ZENO_ROOT/state" "$ZENO_ROOT/inbox/wechat/queue"
fi
PREFIX="$("$BACKEND_DIR/zeno-runtime" launchd-prefix)"
"$BACKEND_DIR/zeno-runtime" generate-launchd --code-dir "$CODE_DIR" --output "$AGENTS_DIR"
UID_NUM="$(id -u)"
for suffix in watch feishu-events catchup prescreen web; do
  label="$PREFIX.$suffix"
  plist="$AGENTS_DIR/$label.plist"
  plutil -lint "$plist"
  if [ "$DRY_RUN" = 1 ]; then continue; fi
  launchctl bootout "gui/$UID_NUM/$label" 2>/dev/null || true
  for _ in $(seq 1 20); do
    if ! launchctl print "gui/$UID_NUM/$label" >/dev/null 2>&1; then break; fi
    sleep 0.5
  done
  launchctl bootstrap "gui/$UID_NUM" "$plist"
  echo "Loaded: $label"
done
if [ "$DRY_RUN" = 1 ]; then echo "Dry run: plists written to $AGENTS_DIR (nothing loaded)"; fi
