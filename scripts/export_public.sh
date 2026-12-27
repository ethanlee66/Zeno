#!/bin/bash
# Export a publishable copy with fresh git history, a personal-data path denylist and a leak scan.
# Usage: scripts/export_public.sh [--worktree] [--patterns <file>] [--require-patterns] [--no-git] <target_dir>
#   --worktree          export the working tree (tracked + untracked, not ignored) instead of HEAD
#   --patterns <file>   owner-specific leak patterns (one ERE per line); default: $ZENO_ROOT/config/
#                       leak_patterns.txt, then ~/ZenoData/config/leak_patterns.txt, then
#                       <code dir>/config/leak_patterns.txt
#   --require-patterns  fail instead of warning when no owner-specific leak patterns are found
#   --no-git            skip initializing a fresh git repo/commit in <target_dir> (used by sync_public.sh)
set -euo pipefail

usage() {
  echo "usage: $0 [--worktree] [--patterns <file>] [--require-patterns] [--no-git] <target_dir>" >&2
  exit 2
}

MODE="archive"; PATTERNS_ARG=""; REQUIRE_PATTERNS=0; NO_GIT=0; TARGET=""
while [ $# -gt 0 ]; do
  case "$1" in
    --worktree) MODE="worktree" ;;
    --patterns) [ $# -ge 2 ] || usage; PATTERNS_ARG="$2"; shift ;;
    --patterns=*) PATTERNS_ARG="${1#--patterns=}" ;;
    --require-patterns) REQUIRE_PATTERNS=1 ;;
    --no-git) NO_GIT=1 ;;
    -h|--help) usage ;;
    -*) echo "unknown option: $1" >&2; usage ;;
    *) [ -z "$TARGET" ] || usage; TARGET="$1" ;;
  esac
  shift
done
[ -n "$TARGET" ] || usage
if [ -n "$PATTERNS_ARG" ] && [ ! -f "$PATTERNS_ARG" ]; then
  echo "patterns file not found: $PATTERNS_ARG" >&2; exit 2
fi
[ -z "$PATTERNS_ARG" ] || PATTERNS_ARG="$(cd "$(dirname "$PATTERNS_ARG")" && pwd)/$(basename "$PATTERNS_ARG")"

CODE_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
mkdir -p "$TARGET"
TARGET="$(cd "$TARGET" && pwd)"
case "$TARGET/" in "$CODE_DIR/"*) echo "target must be outside the repository: $TARGET" >&2; exit 2 ;; esac
[ -z "$(ls -A "$TARGET")" ] || { echo "target dir is not empty: $TARGET" >&2; exit 2; }

HAVE_RG=0
if [ "${ZENO_NO_RG:-0}" != 1 ] && command -v rg >/dev/null 2>&1; then
  HAVE_RG=1
fi

SCAN_TMP="$(mktemp -d "${TMPDIR:-/tmp}/zeno-export-scan.XXXXXX")"
trap 'rm -rf "$SCAN_TMP"' EXIT

# Fast recursive text scan: prefers ripgrep (50-70x faster than BSD grep) and falls back to grep -rnIE
# if rg is unavailable or rejects an ERE construct (exit status 2).
# Usage: scan_text <dir> <""|"-i"> <pattern> [exclude_basename ...]
scan_text() {
  local dir="$1" icase="$2" pat="$3"; shift 3
  if [ "$HAVE_RG" = 1 ]; then
    local args=(--no-config -n --hidden --no-ignore --with-filename --color=never)
    [ -n "$icase" ] && args+=(-i)
    args+=(--glob '!.git/**' --glob '!**/node_modules/**')
    local ex
    for ex in "$@"; do args+=(--glob "!**/$ex"); done
    local rc=0
    (cd "$dir" && rg "${args[@]}" -e "$pat" .) 2>/dev/null || rc=$?
    if [ "$rc" -eq 0 ] || [ "$rc" -eq 1 ]; then return 0; fi
  fi
  local gargs=(-rnIE --exclude-dir=.git --exclude-dir=node_modules)
  [ -n "$icase" ] && gargs+=(-i)
  local ex
  for ex in "$@"; do gargs+=("--exclude=$ex"); done
  (cd "$dir" && grep "${gargs[@]}" -e "$pat" .) || true
}

cd "$CODE_DIR"

if [ "$MODE" = "archive" ]; then
  git archive --format=tar HEAD | tar -x -C "$TARGET"
else
  # Batch export-ignore check (1 git check-attr process + 1 tar stream instead of per-file forks).
  WORKTREE_LIST="$SCAN_TMP/worktree.nul"
  git ls-files -z -co --exclude-standard \
    | git check-attr --stdin -z export-ignore \
    | perl -e '
        use strict; use warnings;
        local $/ = "\0";
        while (defined(my $path = <STDIN>)) {
          my $attr = <STDIN>; my $val = <STDIN>;
          last unless defined $val;
          chomp($path, $attr, $val);
          next unless (-f $path || -l $path);
          next if $val eq "set";
          print $path, "\0";
        }
      ' > "$WORKTREE_LIST"
  if [ -s "$WORKTREE_LIST" ]; then
    tar -cf - --null -T "$WORKTREE_LIST" | tar -xf - -C "$TARGET"
  fi
fi
# git archive emits directory entries for export-ignored trees (dir/** drops the files only); git does not track
# empty directories anyway, so remove them before the guards below look for denied paths.
find "$TARGET" -mindepth 1 -type d -empty -not -path "$TARGET/.git/*" -delete
echo "Exported ($MODE) to $TARGET"

GENERIC='/Users/[A-Za-z0-9._-]+/|/home/[A-Za-z0-9._-]+/|BEGIN [A-Z ]*PRIVATE KEY'
# Documentation placeholders such as /Users/you/ or /home/<name>/ are not leaks: they are masked
# before a hit is re-checked, so only real-looking home directories fail the scan.
PLACEHOLDER='/(Users|home)/(you|your-?name|username|user|me|<[^/>]+>|\$USER|\$\{USER\})/'
PATTERN="${ZENO_LEAK_PATTERN:-${JARVIS_LEAK_PATTERN:-}}"
PATTERN_SRC="environment"
if [ -z "$PATTERN" ]; then
  PATTERN_FILE=""
  for f in "$PATTERNS_ARG" "${ZENO_ROOT:+$ZENO_ROOT/config/leak_patterns.txt}" "$HOME/ZenoData/config/leak_patterns.txt" \
    "$CODE_DIR/config/leak_patterns.txt"; do
    if [ -n "$f" ] && [ -f "$f" ]; then PATTERN_FILE="$f"; break; fi
  done
  if [ -n "$PATTERN_FILE" ]; then
    PATTERN="$(grep -vE '^\s*(#|$)' "$PATTERN_FILE" | paste -sd'|' - || true)"
    PATTERN_SRC="$PATTERN_FILE"
  fi
fi
if [ -z "$PATTERN" ]; then
  if [ "$REQUIRE_PATTERNS" = 1 ]; then
    echo "EXPORT FAILED — no owner-specific leak patterns (--require-patterns). Set ZENO_ROOT, pass" >&2
    echo "--patterns <file>, or create config/leak_patterns.txt (one ERE per line)." >&2
    exit 1
  fi
  echo "WARNING: no owner-specific leak patterns; running generic checks only." >&2
  PATTERN="$GENERIC"
else
  echo "Leak patterns: $(printf '%s' "$PATTERN" | tr '|' '\n' | grep -c .) alternatives from $PATTERN_SRC"
  PATTERN="($PATTERN)|$GENERIC"
fi

# Run independent export guards in parallel, then report in deterministic order.
(
  # Hard denylist: personal data belongs in the data root (~/ZenoData), never in the export.
  cd "$TARGET"
  {
    find config -maxdepth 1 -type f -name '*.json' ! -name '*.example.json' 2>/dev/null
    for p in config/repos.json config/projects.yaml config/leak_patterns.txt CLAUDE.local.md AGENTS.md GEMINI.md \
      .agents state briefs skills/local todos/archive memory/domains memory/archive; do
      [ -e "$p" ] && echo "$p"
    done
    find todos -maxdepth 1 -type f -name '*.md' ! -name 'README.md' 2>/dev/null
    find memory -maxdepth 1 -type f -name '*.md' ! -name '*.example.md' 2>/dev/null
    find inbox \( -type f -o -type l \) ! -path inbox/wechat/README.md ! -path inbox/wechat/buckets.example.json 2>/dev/null
    # Synthetic sample databases under backend/tests/fixtures are versioned on purpose.
    find . \( -name '*.sqlite' -o -name '*.sqlite3' -o -name '*.db' \) -not -path './.git/*' \
      -not -path './backend/tests/fixtures/*' 2>/dev/null
  } | sed 's#^\./##' | sort -u
  # Symlinks to absolute paths point into someone's machine (and name their home directory).
  find . -type l -not -path './.git/*' | while IFS= read -r l; do
    t="$(readlink "$l")"; if [ "${t#/}" != "$t" ]; then printf '%s (absolute symlink)\n' "${l#./}"; fi
  done
) | sed '/^$/d' > "$SCAN_TMP/denied" &

(
  # The website address is public and linked from the READMEs; it names the repository owner. Only this exact address in
  # only these files is masked, so anything else on the same line still counts.
  PUBLIC_SITE='ethanlee66.github.io/Zeno'
  PUBLIC_SITE_FILES='README\.md|README\.zh-CN\.md|scripts/export_public\.sh'
  scan_text "$TARGET" "" "$PATTERN" \
    | sed -E -e "s#$PLACEHOLDER#/<placeholder>/#g" -e "\\%^\./($PUBLIC_SITE_FILES):%s#$PUBLIC_SITE#<website>#g" \
    | grep -E "$PATTERN" || true
) > "$SCAN_TMP/hits" &

(
  if command -v unzip >/dev/null 2>&1; then
    while IFS= read -r -d '' z; do
      zh="$(unzip -p "$z" 2>/dev/null | grep -naE "$PATTERN" | head -5 || true)"
      [ -n "$zh" ] && printf '%s: %s\n' "${z#"$TARGET"/}" "$zh"
    done < <(find "$TARGET" -name '*.zip' -not -path '*/.git/*' -print0)
  fi
) > "$SCAN_TMP/zip_hits" &

(
  # Collected mailbox snapshots must never ship, whatever their content.
  cd "$TARGET" && find . -path './inbox/*/mail/*' -not -path './.git/*' -print | head -5
) > "$SCAN_TMP/mail_hits" &

# Sources of the former built-in WeChat reader. They left this repository; the guard keeps them from coming back.
(
  cd "$TARGET"
  for p in backend/src/vault backend/src/bin/wxquery3.rs backend/tests/vault.rs \
    backend/tests/fixtures/vault backend/tests/fixtures/crypto integrations/wxvault3 scripts/wxquery3 \
    config/wxvault3.example.json; do [ -e "$p" ] && echo "$p"; done || true
) > "$SCAN_TMP/vault_paths" &

(
  # (This script is skipped: it necessarily names the paths it guards.)
  scan_text "$TARGET" "" 'wechat-keys|wxquery3|integrations/wxvault3|WXVAULT3_|share/wxvault3|backend/src/vault' export_public.sh \
    | head -20 || true
) > "$SCAN_TMP/vault_text" &

# Everything in this repository is public. The markers once cut private blocks out of an export; nothing removes them any
# more, so one that comes back with older code would publish what it encloses. (Spelled so that this line is no hit.)
(
  scan_text "$TARGET" "" 'zeno:[p]rivate-' | head -20 || true
) > "$SCAN_TMP/marker_hits" &

wait

DENIED="$(cat "$SCAN_TMP/denied")"
if [ -n "$DENIED" ]; then
  echo "EXPORT FAILED — personal-data paths in the export ($(echo "$DENIED" | wc -l | tr -d ' ')):" >&2
  echo "$DENIED" | head -40 >&2
  echo "These live in the data root; untrack them (git rm --cached) and keep them in .gitignore." >&2
  exit 1
fi

HITS="$(cat "$SCAN_TMP/hits")"
ZIP_HITS="$(cat "$SCAN_TMP/zip_hits")"
MAIL_HITS="$(cat "$SCAN_TMP/mail_hits")"
if [ -n "$MAIL_HITS" ]; then HITS="$HITS"$'\n'"mail snapshots in export: $MAIL_HITS"; fi

VAULT_PATHS="$(cat "$SCAN_TMP/vault_paths")"
VAULT_TEXT="$(cat "$SCAN_TMP/vault_text")"
if [ -n "$VAULT_PATHS" ] || [ -n "$VAULT_TEXT" ]; then
  echo "EXPORT FAILED — sources of the former WeChat reader or references to them in the export:" >&2
  [ -n "$VAULT_PATHS" ] && echo "$VAULT_PATHS" >&2
  [ -n "$VAULT_TEXT" ] && echo "$VAULT_TEXT" >&2
  echo "Remove them: WeChat is read by collector plugins outside this repository." >&2
  exit 1
fi
MARKER_HITS="$(cat "$SCAN_TMP/marker_hits")"
if [ -n "$MARKER_HITS" ]; then
  echo "EXPORT FAILED — markers of private blocks in the export:" >&2
  echo "$MARKER_HITS" >&2
  echo "Private code does not belong in this repository. Remove the block, or only the markers if it may be public." >&2
  exit 1
fi

if [ -n "$HITS" ] || [ -n "$ZIP_HITS" ]; then
  echo "LEAK SCAN FAILED — owner-specific content found in the export:" >&2
  [ -n "$HITS" ] && echo "$HITS" >&2
  [ -n "$ZIP_HITS" ] && printf '%s\n' "$ZIP_HITS" >&2
  echo "Nothing was committed in $TARGET. Fix the sources, then re-export into an empty dir." >&2
  exit 1
fi
echo "Leak scan: clean"

if [ "$NO_GIT" = 0 ]; then
  cd "$TARGET" && git init -q && git add -A
  GIT_AUTHOR_NAME="${EXPORT_GIT_NAME:-Zeno}" GIT_AUTHOR_EMAIL="${EXPORT_GIT_EMAIL:-zeno@example.com}" \
  GIT_COMMITTER_NAME="${EXPORT_GIT_NAME:-Zeno}" GIT_COMMITTER_EMAIL="${EXPORT_GIT_EMAIL:-zeno@example.com}" \
    git commit -q -m "Initial public release"
  echo "Initialized fresh repository with one commit in $TARGET"
fi
