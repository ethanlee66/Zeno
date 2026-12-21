#!/bin/bash
# Export the working tree (uncommitted changes included) to a temp dir and prove it builds on its own.
# Usage: scripts/verify_export.sh [--keep] [--edition public|private] [--patterns <file>] [--require-patterns]
#   --edition private  export the private edition (private-only sources included) and additionally build, test
#                      and lint with --all-features (every private cargo feature); the default-feature build is
#                      still checked.
#   --tree <dir>       verify an already exported tree (as scripts/sync_public.sh does) instead of exporting
set -uo pipefail

KEEP=0; EDITION="public"; EXPORT_ARGS=(); TREE=
while [ $# -gt 0 ]; do
  case "$1" in
    --keep) KEEP=1 ;;
    --edition) EDITION="${2:-}"; shift ;;
    --edition=*) EDITION="${1#--edition=}" ;;
    --patterns) EXPORT_ARGS+=(--patterns "${2:-}"); shift ;;
    --require-patterns) EXPORT_ARGS+=(--require-patterns) ;;
    --tree) TREE="${2:-}"; shift ;;
    *) echo "usage: $0 [--keep] [--edition public|private] [--patterns <file>] [--require-patterns] [--tree <dir>]" >&2; exit 2 ;;
  esac
  shift
done
case "$EDITION" in public|private) ;; *) echo "--edition must be public or private" >&2; exit 2 ;; esac
CODE_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
WORK="$(mktemp -d "${TMPDIR:-/tmp}/zeno-verify-export.XXXXXX")"
OUT="$WORK/export"
if [ -n "$TREE" ]; then
  [ -d "$TREE/backend" ] || { echo "not an exported tree: $TREE" >&2; rm -rf "$WORK"; exit 2; }
  OUT="$(cd "$TREE" && pwd)"
fi
cleanup() { if [ "$KEEP" = 1 ] && [ -z "$TREE" ]; then echo "Kept: $OUT"; else rm -rf "$WORK"; fi; }
trap cleanup EXIT

RESULTS=(); FAILED=0
step() {
  local name="$1"; shift
  echo "==> $name"
  if "$@"; then RESULTS+=("PASS  $name"); else RESULTS+=("FAIL  $name"); FAILED=1; fi
}
export_tree() { bash "$CODE_DIR/scripts/export_public.sh" --worktree --edition "$EDITION" ${EXPORT_ARGS[@]+"${EXPORT_ARGS[@]}"} "$OUT"; }
cargo_in() { local sub="$1"; shift; cargo "$sub" --manifest-path "$OUT/backend/Cargo.toml" "$@"; }
# The backend's Fast Brain tests spawn the bundled Node worker (pi-worker/dist, gitignored): build it first.
pi_worker_build() { pnpm --dir "$OUT/pi-worker" install --frozen-lockfile && pnpm --dir "$OUT/pi-worker" build; }
web_build() { (cd "$OUT/web" && pnpm install --frozen-lockfile && pnpm build); }

# The project's former name may appear only at explicit compatibility sites (docs/MIGRATING.md).
# Whole files that exist to accept or migrate legacy names:
LEGACY_ALLOW_FILES=(
  backend/src/legacy.rs backend/tests/legacy_compat.rs desktop/src/main/legacy.ts desktop/src/tests/legacy.test.ts
  desktop/src/tests/dataroot.test.ts  # legacy root env var / desktop-config key fallbacks
  web/src/legacy.ts
  desktop/scripts/build-backend.mjs  # opt-in legacy binary symlinks
  desktop/scripts/install-macos.mjs  # removes the pre-rename app bundle and migrates its userData config
  docs/MIGRATING.md
  scripts/verify_export.sh           # this guard
)
# Single tokens allowed anywhere: the Electron appId / bundle id (changing it orphans macOS TCC grants and
# userData), the persisted desktop-config key, and shell `${LEGACY_ENV:-...}` fallbacks in the launchd/export scripts.
LEGACY_ALLOW_TOKENS='com\.jarvis\.desktop|jarvisRoot|\$\{JARVIS_[A-Z_]+:-'
legacy_name_guard() {
  local f hits
  hits="$(cd "$OUT" && grep -rnIi --exclude-dir=.git --exclude-dir=node_modules jarvis . | sed 's#^\./##' \
    | while IFS= read -r line; do
        f="${line%%:*}"; skip=0
        for a in "${LEGACY_ALLOW_FILES[@]}"; do [ "$f" = "$a" ] && skip=1 && break; done
        [ "$skip" = 1 ] && continue
        rest="$(printf '%s' "${line#*:*:}" | sed -E "s/$LEGACY_ALLOW_TOKENS//g")"
        printf '%s' "$rest" | grep -qi jarvis && printf '%s\n' "$line"
      done)"
  if [ -n "$hits" ]; then
    echo "Legacy name outside the allow-list (scripts/verify_export.sh):" >&2
    echo "$hits" | head -40 >&2
    return 1
  fi
}

if [ -z "$TREE" ]; then step "export + leak scan" export_tree; else echo "Verifying exported tree: $OUT"; fi
[ "$FAILED" = 0 ] && step "legacy-name guard" legacy_name_guard
if [ "$FAILED" = 0 ]; then
  # Separate target dir so the private checkout's build cache never masks a missing source file.
  export CARGO_TARGET_DIR="$WORK/target"
  step "pi-worker build" pi_worker_build
  step "cargo build --release" cargo_in build --locked --release
  step "cargo test" cargo_in test --locked
  step "cargo clippy -D warnings" cargo_in clippy --locked --all-targets -- -D warnings
  if [ "$EDITION" = "private" ]; then
    # All features = every private-only feature (WeChat snapshot, private runner plugins, ...) the private export carries.
    step "cargo build --release (all features)" cargo_in build --locked --release --all-features
    step "cargo test (all features)" cargo_in test --locked --all-features
    step "cargo clippy -D warnings (all features)" cargo_in clippy --locked --all-targets --all-features -- -D warnings
  fi
  step "web build" web_build
fi

echo; echo "== verify_export summary ($EDITION edition) =="
printf '%s\n' "${RESULTS[@]}"
if [ "$FAILED" = 0 ]; then echo "RESULT: PASS"; else echo "RESULT: FAIL"; fi
exit "$FAILED"
