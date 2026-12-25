#!/bin/bash
# Sync this checkout into a local clone of the public (or private) repository as one new commit.
# Usage: scripts/sync_public.sh <clone_dir> [--edition public|private] [--patterns <file>] [--worktree]
#                               [--quick] [--release] [--fresh|--no-cache] [--local|--remote]
#   Exports HEAD (or the working tree with --worktree) with scripts/export_public.sh --require-patterns,
#   proves the export builds with scripts/verify_export.sh --tree, mirrors it into <clone_dir>
#   (rsync --delete, the clone's .git untouched) and commits "Sync from private <sha>".
#   Never pushes: review the commit in <clone_dir>, then push it yourself.
#   Author/committer default to Zeno <zeno@example.com>; override with EXPORT_GIT_NAME / EXPORT_GIT_EMAIL.
#   --quick             pass --quick to verify_export.sh (full privacy/leak/legacy guards + build/clippy; skip cargo test)
#   --release           pass --release to verify_export.sh (also run cargo build --release)
#   --fresh/--no-cache  pass --fresh to verify_export.sh (clean-room rebuild without cache)
#   --local/--remote    pass --local or --remote to verify_export.sh (default auto-uses rcargo if reachable)
set -euo pipefail

usage() {
  echo "usage: $0 <clone_dir> [--edition public|private] [--patterns <file>] [--worktree] [--quick] [--release] [--fresh|--no-cache] [--local|--remote]" >&2
  exit 2
}

T0="$(date +%s)"
CLONE=""; EDITION="public"; EXPORT_ARGS=(); VERIFY_ARGS=()
while [ $# -gt 0 ]; do
  case "$1" in
    --edition) [ $# -ge 2 ] || usage; EDITION="$2"; shift ;;
    --edition=*) EDITION="${1#--edition=}" ;;
    --patterns) [ $# -ge 2 ] || usage; EXPORT_ARGS+=(--patterns "$2"); shift ;;
    --patterns=*) EXPORT_ARGS+=(--patterns "${1#--patterns=}") ;;
    --worktree) EXPORT_ARGS+=(--worktree) ;;
    --quick) VERIFY_ARGS+=(--quick) ;;
    --release) VERIFY_ARGS+=(--release) ;;
    --fresh|--no-cache) VERIFY_ARGS+=(--fresh) ;;
    --local) VERIFY_ARGS+=(--local) ;;
    --remote) VERIFY_ARGS+=(--remote) ;;
    -h|--help) usage ;;
    -*) echo "unknown option: $1" >&2; usage ;;
    *) [ -z "$CLONE" ] || usage; CLONE="$1" ;;
  esac
  shift
done
[ -n "$CLONE" ] || usage
case "$EDITION" in public|private) ;; *) echo "--edition must be public or private" >&2; exit 2 ;; esac
command -v rsync >/dev/null 2>&1 || { echo "rsync is required" >&2; exit 2; }

CODE_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
[ -d "$CLONE" ] || { echo "clone dir does not exist: $CLONE" >&2; exit 2; }
CLONE="$(cd "$CLONE" && pwd -P)"
CODE_REAL="$(cd "$CODE_DIR" && pwd -P)"
case "$CLONE/" in "$CODE_REAL/"*) echo "clone dir must be outside this repository: $CLONE" >&2; exit 2 ;; esac
TOP="$(git -C "$CLONE" rev-parse --show-toplevel 2>/dev/null || true)"
[ -n "$TOP" ] && [ "$(cd "$TOP" && pwd -P)" = "$CLONE" ] || { echo "not the root of a git repository: $CLONE" >&2; exit 2; }
[ "$(git -C "$CLONE" rev-parse --path-format=absolute --git-common-dir)" != \
  "$(git -C "$CODE_DIR" rev-parse --path-format=absolute --git-common-dir)" ] || { echo "clone dir shares this repository's .git" >&2; exit 2; }
[ -z "$(git -C "$CLONE" status --porcelain)" ] || { echo "clone dir has uncommitted changes: $CLONE" >&2; exit 2; }

SHA="$(git -C "$CODE_DIR" rev-parse --short HEAD)"
WORK="$(mktemp -d "${TMPDIR:-/tmp}/zeno-sync.XXXXXX")"
trap 'rm -rf "$WORK"' EXIT
EXP="$WORK/export"

bash "$CODE_DIR/scripts/export_public.sh" --edition "$EDITION" --require-patterns --no-git \
  ${EXPORT_ARGS[@]+"${EXPORT_ARGS[@]}"} "$EXP"
bash "$CODE_DIR/scripts/verify_export.sh" --edition "$EDITION" --tree "$EXP" \
  ${VERIFY_ARGS[@]+"${VERIFY_ARGS[@]}"}

rsync -ac --delete --exclude /.git "$EXP/" "$CLONE/"
cd "$CLONE"
git add -A
T1="$(date +%s)"
if git diff --cached --quiet; then
  echo "Nothing to commit: $CLONE already matches $EDITION export of $SHA ($((T1 - T0))s)."
  exit 0
fi
GIT_AUTHOR_NAME="${EXPORT_GIT_NAME:-Zeno}" GIT_AUTHOR_EMAIL="${EXPORT_GIT_EMAIL:-zeno@example.com}" \
GIT_COMMITTER_NAME="${EXPORT_GIT_NAME:-Zeno}" GIT_COMMITTER_EMAIL="${EXPORT_GIT_EMAIL:-zeno@example.com}" \
  git commit -q -m "Sync from private $SHA"
echo "Committed in $CLONE ($EDITION edition, from $SHA, $((T1 - T0))s):"
git show --stat --format='%h %s' HEAD
echo "Not pushed. Review, then: git -C \"$CLONE\" push"
