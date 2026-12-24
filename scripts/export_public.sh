#!/bin/bash
# Export a publishable copy with fresh git history, a personal-data path denylist and a leak scan.
# Usage: scripts/export_public.sh [--worktree] [--edition public|private] [--patterns <file>]
#                                 [--require-patterns] <target_dir>
#   --worktree          export the working tree (tracked + untracked, not ignored) instead of HEAD
#   --edition public    (default) drop the private-only block (.gitattributes), Markdown private blocks and
#                       zeno:private source blocks
#   --edition private   keep the WeChat snapshot sources and private blocks; every other check still applies
#   --patterns <file>   owner-specific leak patterns (one ERE per line); default: $ZENO_ROOT/config/
#                       leak_patterns.txt, then ~/ZenoData/config/leak_patterns.txt, then
#                       <code dir>/config/leak_patterns.txt
#   --require-patterns  fail instead of warning when no owner-specific leak patterns are found
set -euo pipefail

usage() {
  echo "usage: $0 [--worktree] [--edition public|private] [--patterns <file>] [--require-patterns] <target_dir>" >&2
  exit 2
}

MODE="archive"; EDITION="public"; PATTERNS_ARG=""; REQUIRE_PATTERNS=0; TARGET=""
while [ $# -gt 0 ]; do
  case "$1" in
    --worktree) MODE="worktree" ;;
    --edition) [ $# -ge 2 ] || usage; EDITION="$2"; shift ;;
    --edition=*) EDITION="${1#--edition=}" ;;
    --patterns) [ $# -ge 2 ] || usage; PATTERNS_ARG="$2"; shift ;;
    --patterns=*) PATTERNS_ARG="${1#--patterns=}" ;;
    --require-patterns) REQUIRE_PATTERNS=1 ;;
    -h|--help) usage ;;
    -*) echo "unknown option: $1" >&2; usage ;;
    *) [ -z "$TARGET" ] || usage; TARGET="$1" ;;
  esac
  shift
done
[ -n "$TARGET" ] || usage
case "$EDITION" in public|private) ;; *) echo "--edition must be public or private" >&2; exit 2 ;; esac
if [ -n "$PATTERNS_ARG" ] && [ ! -f "$PATTERNS_ARG" ]; then
  echo "patterns file not found: $PATTERNS_ARG" >&2; exit 2
fi
[ -z "$PATTERNS_ARG" ] || PATTERNS_ARG="$(cd "$(dirname "$PATTERNS_ARG")" && pwd)/$(basename "$PATTERNS_ARG")"

CODE_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
mkdir -p "$TARGET"
TARGET="$(cd "$TARGET" && pwd)"
case "$TARGET/" in "$CODE_DIR/"*) echo "target must be outside the repository: $TARGET" >&2; exit 2 ;; esac
[ -z "$(ls -A "$TARGET")" ] || { echo "target dir is not empty: $TARGET" >&2; exit 2; }

cd "$CODE_DIR"

# Paths of the private-only block in .gitattributes (the local WeChat snapshot, wechat-vault feature).
# Patterns are a literal path or `<dir>/**`; PRIVATE_TREE holds the plain prefixes git ls-tree accepts.
PRIVATE_SPECS=(); PRIVATE_TREE=()
while IFS= read -r p; do
  case "$p" in
    */\*\*) PRIVATE_TREE+=("${p%/\*\*}/") ;;
    *[\*\?\[]*) echo "unsupported private-only pattern in .gitattributes: $p" >&2; exit 2 ;;
    *) PRIVATE_TREE+=("$p") ;;
  esac
  PRIVATE_SPECS+=(":(glob)$p")
done < <(sed -n '/^# BEGIN private-only/,/^# END private-only/p' .gitattributes | grep -vE '^\s*(#|$)' | awk '{print $1}')

if [ "$MODE" = "archive" ]; then
  git archive --format=tar HEAD | tar -x -C "$TARGET"
  if [ "$EDITION" = "private" ] && [ "${#PRIVATE_SPECS[@]}" -gt 0 ]; then
    # git archive always honours export-ignore; add the private-only files back from HEAD.
    git ls-tree -r -z HEAD -- "${PRIVATE_TREE[@]}" | while IFS= read -r -d '' entry; do
      meta="${entry%%$'\t'*}"; f="${entry#*$'\t'}"; fmode="${meta%% *}"; obj="${meta##* }"
      mkdir -p "$TARGET/$(dirname "$f")"
      case "$fmode" in
        120000) ln -s "$(git cat-file blob "$obj")" "$TARGET/$f" ;;
        100755) git cat-file blob "$obj" >"$TARGET/$f"; chmod 755 "$TARGET/$f" ;;
        *) git cat-file blob "$obj" >"$TARGET/$f" ;;
      esac
    done
  fi
else
  PRIVATE_LIST=""
  if [ "$EDITION" = "private" ] && [ "${#PRIVATE_SPECS[@]}" -gt 0 ]; then
    PRIVATE_LIST="$(git ls-files -co --exclude-standard -- "${PRIVATE_SPECS[@]}")"
  fi
  git ls-files -z -co --exclude-standard | while IFS= read -r -d '' f; do
    [ -f "$f" ] || continue
    case "$(git check-attr export-ignore -- "$f")" in
      *": export-ignore: set") printf '%s\n' "$PRIVATE_LIST" | grep -qxF -- "$f" || continue ;;
    esac
    mkdir -p "$TARGET/$(dirname "$f")" && cp -p "$f" "$TARGET/$f"
  done
fi
# git archive emits directory entries for export-ignored trees (dir/** drops the files only); git does not track
# empty directories anyway, so remove them before the guards below look for private paths.
find "$TARGET" -mindepth 1 -type d -empty -not -path "$TARGET/.git/*" -delete
echo "Exported ($MODE, $EDITION edition) to $TARGET"

MARKER_RE='<!--[[:space:]]*zeno:private-(begin|end)[[:space:]]*-->'
if [ "$EDITION" = "public" ]; then
  # Private-only build metadata: the export-ignore block naming the WeChat snapshot sources, and the
  # wxquery3 [[bin]] stanza (Cargo errors on an explicit bin whose source file is absent).
  if [ -f "$TARGET/.gitattributes" ]; then
    sed -i.bak '/^# BEGIN private-only/,/^# END private-only/d' "$TARGET/.gitattributes" && rm -f "$TARGET/.gitattributes.bak"
  fi
  if [ -f "$TARGET/backend/Cargo.toml" ]; then
    perl -0pi -e 's/# export_public\.sh strips this stanza[^\n]*\n\[\[bin\]\]\nname = "wxquery3"\n[^\n]*\n\n?//' "$TARGET/backend/Cargo.toml"
    perl -0pi -e 's/# export_public\.sh strips this stanza[^\n]*\n\[\[bin\]\]\nname = "zeno-runner-t3"\n[^\n]*\n\n?//' "$TARGET/backend/Cargo.toml"
    perl -0pi -e 's/# Optional private T3 Code[^\n]*\nrunner-t3 = \[\]\n//' "$TARGET/backend/Cargo.toml"
  fi
  if [ -f "$TARGET/backend/src/lib.rs" ]; then
    perl -0pi -e 's/#\[cfg\(feature = "runner-t3"\)\]\npub mod t3_runner;\n//' "$TARGET/backend/src/lib.rs"
  fi
  # Markdown private blocks (e.g. the README private-edition notice) are dropped, markers included.
  while IFS= read -r -d '' md; do
    grep -qE "$MARKER_RE" "$md" || continue
    perl -0pi -e 's/<!--\s*zeno:private-begin\s*-->.*?<!--\s*zeno:private-end\s*-->[ \t]*\n?(?:[ \t]*\n)?//gs' "$md"
  done < <(find "$TARGET" -name '*.md' -not -path '*/.git/*' -not -path '*/node_modules/*' -print0)
  MARKERS_LEFT="$(cd "$TARGET" && grep -rnlE --include='*.md' --exclude-dir=.git --exclude-dir=node_modules "$MARKER_RE" . || true)"
  if [ -n "$MARKERS_LEFT" ]; then
    echo "EXPORT FAILED — unbalanced zeno:private markers left in:" >&2
    echo "$MARKERS_LEFT" >&2
    exit 1
  fi
  # Source private blocks (private-only features wired into shared files, e.g. a cargo feature, a route hook,
  # an import): every line from a comment line holding only the begin marker (`//`, `#` or JSX `{/* */}`)
  # through the matching end-marker line is dropped. Nested, stray, unclosed or inline markers fail the export.
  while IFS= read -r -d '' src; do
    grep -qE 'zeno:private-(begin|end)' "$src" || continue
    if ! perl -i -ne '
      BEGIN { $open = 0 }
      my $c = qr{^\s*(?://|#|\{/\*)\s*zeno:private-};
      if (/${c}begin\b/) { die "nested begin marker at line $.\n" if $open; $open = $.; next }
      if (/${c}end\b/) { die "end marker without begin at line $.\n" unless $open; $open = 0; next }
      die "marker not on its own comment line at line $.\n" if /zeno:private-(?:begin|end)/;
      print unless $open;
      END { die "begin marker at line $open is never closed\n" if $open }
    ' "$src"; then
      echo "EXPORT FAILED — unbalanced zeno:private source markers in ${src#"$TARGET"/}" >&2
      exit 1
    fi
  done < <(find "$TARGET" -type f \( -name '*.rs' -o -name '*.ts' -o -name '*.tsx' -o -name '*.mts' -o -name '*.js' \
    -o -name '*.mjs' -o -name '*.cjs' -o -name '*.toml' -o -name '*.yml' -o -name '*.yaml' \) \
    -not -path '*/.git/*' -not -path '*/node_modules/*' -print0)
fi

# Hard denylist: personal data belongs in the data root (~/ZenoData), never in either edition.
DENIED="$(cd "$TARGET" && {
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
} | sed 's#^\./##' | sort -u)"
# Symlinks to absolute paths point into someone's machine (and name their home directory).
DENIED="$DENIED$(cd "$TARGET" && find . -type l -not -path './.git/*' | while IFS= read -r l; do
  t="$(readlink "$l")"; if [ "${t#/}" != "$t" ]; then printf '\n%s (absolute symlink)' "${l#./}"; fi
done)"
DENIED="$(printf '%s' "$DENIED" | sed '/^$/d')"
if [ -n "$DENIED" ]; then
  echo "EXPORT FAILED — personal-data paths in the export ($(echo "$DENIED" | wc -l | tr -d ' ')):" >&2
  echo "$DENIED" | head -40 >&2
  echo "These live in the data root; untrack them (git rm --cached) and keep them in .gitignore." >&2
  exit 1
fi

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

# The website address is public and linked from the READMEs; it names the repository owner. Only this exact address in
# only these files is masked, so anything else on the same line still counts.
PUBLIC_SITE='ethanlee66.github.io/Zeno'
PUBLIC_SITE_FILES='README\.md|README\.zh-CN\.md|scripts/export_public\.sh'
HITS="$(cd "$TARGET" && grep -rnIE --exclude-dir=.git --exclude-dir=node_modules "$PATTERN" . \
  | sed -E -e "s#$PLACEHOLDER#/<placeholder>/#g" -e "\\%^\./($PUBLIC_SITE_FILES):%s#$PUBLIC_SITE#<website>#g" | grep -E "$PATTERN" || true)"
ZIP_HITS=""
if command -v unzip >/dev/null 2>&1; then
  while IFS= read -r -d '' z; do
    zh="$(unzip -p "$z" 2>/dev/null | grep -naE "$PATTERN" | head -5 || true)"
    [ -n "$zh" ] && ZIP_HITS+="${z#"$TARGET"/}: $zh"$'\n'
  done < <(find "$TARGET" -name '*.zip' -not -path '*/.git/*' -print0)
fi

# Collected mailbox snapshots must never ship, whatever their content.
MAIL_HITS="$(cd "$TARGET" && find . -path './inbox/*/mail/*' -not -path './.git/*' -print | head -5)"
if [ -n "$MAIL_HITS" ]; then HITS="$HITS"$'\n'"mail snapshots in export: $MAIL_HITS"; fi

# The local WeChat snapshot (wechat-vault) is private: its sources must never ship publicly.
if [ "$EDITION" = "public" ]; then
  VAULT_PATHS="$(cd "$TARGET" && for p in backend/src/vault backend/src/bin/wxquery3.rs backend/tests/vault.rs \
    backend/tests/fixtures/vault backend/tests/fixtures/crypto integrations/wxvault3 scripts/wxquery3 \
    config/wxvault3.example.json docs/private; do [ -e "$p" ] && echo "$p"; done || true)"
  # (This script is skipped: it necessarily names the paths it guards.)
  VAULT_TEXT="$(cd "$TARGET" && grep -rnIE --exclude-dir=.git --exclude-dir=node_modules --exclude=export_public.sh \
    'wechat-keys|wxquery3|integrations/wxvault3|WXVAULT3_|share/wxvault3|backend/src/vault' . | head -20 || true)"
  if [ -n "$VAULT_PATHS" ] || [ -n "$VAULT_TEXT" ]; then
    echo "EXPORT FAILED — private WeChat snapshot sources or references in the export:" >&2
    [ -n "$VAULT_PATHS" ] && echo "$VAULT_PATHS" >&2
    [ -n "$VAULT_TEXT" ] && echo "$VAULT_TEXT" >&2
    echo "Mark them export-ignore (.gitattributes private-only block) or remove the references." >&2
    exit 1
  fi
  # Names of private tools: listed only in the private-only block of .gitattributes (never exported), so that the public
  # copy of this script does not name them either.
  PRIVATE_WORDS="$(sed -n 's/^# private-words:[[:space:]]*//p' "$CODE_DIR/.gitattributes")"
  if [ -n "$PRIVATE_WORDS" ]; then
    WORD_HITS="$(cd "$TARGET" && { find . -path ./.git -prune -o -path '*/node_modules' -prune -o -print | grep -iE "$PRIVATE_WORDS"; \
      grep -rniIE --exclude-dir=.git --exclude-dir=node_modules "$PRIVATE_WORDS" .; } | head -20 || true)"
    if [ -n "$WORD_HITS" ]; then
      echo "EXPORT FAILED — a private tool is named in the public export:" >&2
      echo "$WORD_HITS" >&2
      echo "Mark the files export-ignore (.gitattributes private-only block) or remove the references." >&2
      exit 1
    fi
  fi
  # Public edition must carry zero T3 Code sources, docs, config keys, or branding.
  T3_PATHS="$(cd "$TARGET" && for p in backend/src/t3_runner backend/src/bin/zeno-runner-t3.rs backend/tests/t3_runner.rs \
    backend/src/t3.rs docs/t3-cards.md docs/zh-CN/t3-cards.md; do [ -e "$p" ] && echo "$p"; done || true)"
  T3_TEXT="$(cd "$TARGET" && grep -rnIE --exclude-dir=.git --exclude-dir=node_modules --exclude=export_public.sh --exclude=verify_export.sh \
    't3\.codes|T3 Code|zeno-runner-t3|runner-t3|t3_runner|t3_coding_session|auto_t3_proposals|t3_bin|t3_base_dir|t3_models|t3-workspace|T3CODE_HOME|zeno_propose_t3_session|T3ApprovalCard|T3ModelPicker|/api/proposals/t3|/api/t3/|backend/src/t3\.rs' . | head -20 || true)"
  if [ -n "$T3_PATHS" ] || [ -n "$T3_TEXT" ]; then
    echo "EXPORT FAILED — private T3 runner sources or T3 Code references in the public export:" >&2
    [ -n "$T3_PATHS" ] && echo "$T3_PATHS" >&2
    [ -n "$T3_TEXT" ] && echo "$T3_TEXT" >&2
    echo "Keep T3 integration inside the private-only block or remove public T3 references." >&2
    exit 1
  fi
  # Public edition must carry zero voice (speech) sources, strings, docs or permissions. Unrelated uses of the
  # word are allow-listed per file by voice_allowed: "Invoice" test data, "in the owner's (own) voice" (reply-draft
  # schema and prompt), the WeChat "[voice]" / "[Voice]" placeholders, WeCom "voice" message payloads, and "invoices" in the chat rules.
  VOICE_RE='[Vv]oice|VOICE|gemini-api|NSMicrophone|SpeakMessage|autoSpeak'
  # The tone of reply drafts (docs/design/reply-voice.md) is public and also called "voice": its names are allowed
  # everywhere, and any "voice" in the files that hold only this feature (they cannot use the speech module: the export
  # would not build).
  TONE_RE="[Rr]eply[_-]voice|[Dd]raftVoice|VoiceInfo|voice(Person|Mixed|Workspace)|unvoiced|draft\\.(h\\.)?voice|owner's (own )?voice|voice: None|voice\\?: DraftVoice"
  voice_allowed() {  # <file> <matched text> -> the text with the allowed tokens removed
    local text; text="$(printf '%s' "$2" | sed -E "s/$TONE_RE//g")"
    case "$1" in
      backend/src/brain/triage.rs) text="${text//Invoice/}" ;;
      backend/src/signals.rs) text="${text//'"[voice]"'/}" ;;
      backend/src/search.rs) text="${text//'"[Voice]"'/}" ;;
      backend/src/sync/wecom_ws.rs) text="${text//'"voice"'/}" ;;
      scripts/prompts/*/chat_rules.md) text="${text//invoices/}" ;;
      backend/src/reply_voice.rs|backend/src/draft_compose.rs|backend/src/outbox.rs|docs/design/reply-voice.md|web/src/components/ask/DraftVoiceNote.tsx)
        text="${text//[Vv]oice/}" ;;
    esac
    printf '%s' "$text"
  }
  VOICE_PATHS="$(cd "$TARGET" && for p in backend/src/voice.rs web/src/private desktop/src/main/permissions.ts \
    desktop/src/tests/permissions.test.ts; do [ -e "$p" ] && echo "$p"; done || true)"
  VOICE_TEXT="$(cd "$TARGET" && grep -rnIE --exclude-dir=.git --exclude-dir=node_modules --exclude=export_public.sh "$VOICE_RE" . \
    | sed 's#^\./##' | while IFS= read -r line; do
      voice_allowed "${line%%:*}" "${line#*:*:}" | grep -qE "$VOICE_RE" && printf '%s\n' "$line"
    done | head -20 || true)"
  if [ -n "$VOICE_PATHS" ] || [ -n "$VOICE_TEXT" ]; then
    echo "EXPORT FAILED — private voice sources or references in the public export:" >&2
    [ -n "$VOICE_PATHS" ] && echo "$VOICE_PATHS" >&2
    [ -n "$VOICE_TEXT" ] && echo "$VOICE_TEXT" >&2
    echo "Keep voice in the private-only block / zeno:private markers or remove the references." >&2
    exit 1
  fi
fi

if [ -n "$HITS" ] || [ -n "$ZIP_HITS" ]; then
  echo "LEAK SCAN FAILED — owner-specific content found in the export:" >&2
  [ -n "$HITS" ] && echo "$HITS" >&2
  [ -n "$ZIP_HITS" ] && printf '%s' "$ZIP_HITS" >&2
  echo "Nothing was committed in $TARGET. Fix the sources, then re-export into an empty dir." >&2
  exit 1
fi
echo "Leak scan: clean"

cd "$TARGET" && git init -q && git add -A
GIT_AUTHOR_NAME="${EXPORT_GIT_NAME:-Zeno}" GIT_AUTHOR_EMAIL="${EXPORT_GIT_EMAIL:-zeno@example.com}" \
GIT_COMMITTER_NAME="${EXPORT_GIT_NAME:-Zeno}" GIT_COMMITTER_EMAIL="${EXPORT_GIT_EMAIL:-zeno@example.com}" \
  git commit -q -m "Initial $EDITION release"
echo "Initialized fresh repository with one commit in $TARGET"
