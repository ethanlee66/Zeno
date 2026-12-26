#!/bin/bash
# Export a publishable copy with fresh git history, a personal-data path denylist and a leak scan.
# Usage: scripts/export_public.sh [--worktree] [--edition public|private] [--patterns <file>]
#                                 [--require-patterns] [--no-git] <target_dir>
#   --worktree          export the working tree (tracked + untracked, not ignored) instead of HEAD
#   --edition public    (default) drop the private-only block (.gitattributes), Markdown private blocks and
#                       zeno:private source blocks
#   --edition private   keep the WeChat snapshot sources and private blocks; every other check still applies
#   --patterns <file>   owner-specific leak patterns (one ERE per line); default: $ZENO_ROOT/config/
#                       leak_patterns.txt, then ~/ZenoData/config/leak_patterns.txt, then
#                       <code dir>/config/leak_patterns.txt
#   --require-patterns  fail instead of warning when no owner-specific leak patterns are found
#   --no-git            skip initializing a fresh git repo/commit in <target_dir> (used by sync_public.sh)
set -euo pipefail

usage() {
  echo "usage: $0 [--worktree] [--edition public|private] [--patterns <file>] [--require-patterns] [--no-git] <target_dir>" >&2
  exit 2
}

MODE="archive"; EDITION="public"; PATTERNS_ARG=""; REQUIRE_PATTERNS=0; NO_GIT=0; TARGET=""
while [ $# -gt 0 ]; do
  case "$1" in
    --worktree) MODE="worktree" ;;
    --edition) [ $# -ge 2 ] || usage; EDITION="$2"; shift ;;
    --edition=*) EDITION="${1#--edition=}" ;;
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

# Print NUL-delimited relative paths matching <pattern> under <dir> for the given filename globs.
# Usage: scan_files_nul <dir> <pattern> <glob> [glob ...]
scan_files_nul() {
  local dir="$1" pat="$2"; shift 2
  if [ "$HAVE_RG" = 1 ]; then
    local args=(--no-config -l -0 --hidden --no-ignore)
    local g
    for g in "$@"; do args+=(--glob "$g"); done
    args+=(--glob '!.git/**' --glob '!**/node_modules/**')
    local rc=0
    (cd "$dir" && rg "${args[@]}" -e "$pat" .) 2>/dev/null || rc=$?
    if [ "$rc" -eq 0 ] || [ "$rc" -eq 1 ]; then return 0; fi
  fi
  local fargs=()
  local g first=1
  for g in "$@"; do
    if [ "$first" = 1 ]; then first=0; else fargs+=(-o); fi
    fargs+=(-name "$g")
  done
  (cd "$dir" && find . -type f \( "${fargs[@]}" \) -not -path './.git/*' -not -path '*/node_modules/*' -print0 \
    | xargs -0 grep -lE -e "$pat" 2>/dev/null | tr '\n' '\0') || true
}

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
  # Batch export-ignore check (1 git check-attr process + 1 tar stream instead of per-file forks).
  PRIV_NUL="$SCAN_TMP/priv.nul"
  : > "$PRIV_NUL"
  if [ "$EDITION" = "private" ] && [ "${#PRIVATE_SPECS[@]}" -gt 0 ]; then
    git ls-files -z -co --exclude-standard -- "${PRIVATE_SPECS[@]}" > "$PRIV_NUL"
  fi
  WORKTREE_LIST="$SCAN_TMP/worktree.nul"
  git ls-files -z -co --exclude-standard \
    | git check-attr --stdin -z export-ignore \
    | perl -e '
        use strict; use warnings;
        my %priv;
        if (open my $pf, "<", $ARGV[0]) {
          local $/ = "\0";
          while (defined(my $p = <$pf>)) { chomp $p; $priv{$p} = 1 if length $p; }
          close $pf;
        }
        local $/ = "\0";
        while (defined(my $path = <STDIN>)) {
          my $attr = <STDIN>; my $val = <STDIN>;
          last unless defined $val;
          chomp($path, $attr, $val);
          next unless (-f $path || -l $path);
          next if ($val eq "set" && !$priv{$path});
          print $path, "\0";
        }
      ' "$PRIV_NUL" > "$WORKTREE_LIST"
  if [ -s "$WORKTREE_LIST" ]; then
    tar -cf - --null -T "$WORKTREE_LIST" | tar -xf - -C "$TARGET"
  fi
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
    perl -0pi -e '
      s/# export_public\.sh strips this stanza[^\n]*\n\[\[bin\]\]\nname = "wxquery3"\n[^\n]*\n\n?//;
      s/# export_public\.sh strips this stanza[^\n]*\n\[\[bin\]\]\nname = "zeno-runner-t3"\n[^\n]*\n\n?//;
      s/# Optional private T3 Code[^\n]*\nrunner-t3 = \[\]\n//;
    ' "$TARGET/backend/Cargo.toml"
  fi
  if [ -f "$TARGET/backend/src/lib.rs" ]; then
    perl -0pi -e 's/#\[cfg\(feature = "runner-t3"\)\]\npub mod t3_runner;\n//' "$TARGET/backend/src/lib.rs"
  fi
  # Markdown private blocks (e.g. the README private-edition notice) are dropped, markers included.
  MD_FILES=()
  while IFS= read -r -d '' md; do
    MD_FILES+=("$TARGET/${md#./}")
  done < <(scan_files_nul "$TARGET" "$MARKER_RE" '*.md')
  if [ "${#MD_FILES[@]}" -gt 0 ]; then
    perl -0pi -e 's/<!--\s*zeno:private-begin\s*-->.*?<!--\s*zeno:private-end\s*-->[ \t]*\n?(?:[ \t]*\n)?//gs' "${MD_FILES[@]}"
  fi
  MARKERS_LEFT="$(scan_files_nul "$TARGET" "$MARKER_RE" '*.md' | tr '\0' '\n')"
  if [ -n "$MARKERS_LEFT" ]; then
    echo "EXPORT FAILED — unbalanced zeno:private markers left in:" >&2
    echo "$MARKERS_LEFT" >&2
    exit 1
  fi
  # Source private blocks (private-only features wired into shared files, e.g. a cargo feature, a route hook,
  # an import): every line from a comment line holding only the begin marker (`//`, `#` or JSX `{/* */}`)
  # through the matching end-marker line is dropped. Nested, stray, unclosed or inline markers fail the export.
  while IFS= read -r -d '' rel; do
    src="$TARGET/${rel#./}"
    if ! perl -i -ne '
      BEGIN { $open = 0 }
      my $c = qr{^\s*(?://|#|\{/\*)\s*zeno:private-};
      if (/${c}begin\b/) { die "nested begin marker at line $.\n" if $open; $open = $.; next }
      if (/${c}end\b/) { die "end marker without begin at line $.\n" unless $open; $open = 0; next }
      die "marker not on its own comment line at line $.\n" if /zeno:private-(?:begin|end)/;
      print unless $open;
      END { die "begin marker at line $open is never closed\n" if $open }
    ' "$src"; then
      echo "EXPORT FAILED — unbalanced zeno:private source markers in ${rel#./}" >&2
      exit 1
    fi
  done < <(scan_files_nul "$TARGET" 'zeno:private-(begin|end)' \
    '*.rs' '*.ts' '*.tsx' '*.mts' '*.js' '*.mjs' '*.cjs' '*.toml' '*.yml' '*.yaml' '*.kt')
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

# Run independent export guards in parallel, then report in deterministic order.
(
  # Hard denylist: personal data belongs in the data root (~/ZenoData), never in either edition.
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

if [ "$EDITION" = "public" ]; then
  (
    cd "$TARGET"
    for p in backend/src/vault backend/src/bin/wxquery3.rs backend/tests/vault.rs \
      backend/tests/fixtures/vault backend/tests/fixtures/crypto integrations/wxvault3 scripts/wxquery3 \
      config/wxvault3.example.json docs/private; do [ -e "$p" ] && echo "$p"; done || true
  ) > "$SCAN_TMP/vault_paths" &

  (
    # (This script is skipped: it necessarily names the paths it guards.)
    scan_text "$TARGET" "" 'wechat-keys|wxquery3|integrations/wxvault3|WXVAULT3_|share/wxvault3|backend/src/vault' export_public.sh \
      | head -20 || true
  ) > "$SCAN_TMP/vault_text" &

  # Names of private tools: listed only in the private-only block of .gitattributes (never exported), so that the public
  # copy of this script does not name them either.
  PRIVATE_WORDS="$(sed -n 's/^# private-words:[[:space:]]*//p' "$CODE_DIR/.gitattributes")"
  (
    if [ -n "$PRIVATE_WORDS" ]; then
      {
        (cd "$TARGET" && find . -path ./.git -prune -o -path '*/node_modules' -prune -o -print | grep -iE "$PRIVATE_WORDS" || true)
        scan_text "$TARGET" "-i" "$PRIVATE_WORDS"
      } | head -20 || true
    fi
  ) > "$SCAN_TMP/word_hits" &

  (
    cd "$TARGET"
    for p in backend/src/t3_runner backend/src/bin/zeno-runner-t3.rs backend/tests/t3_runner.rs \
      backend/src/t3.rs docs/t3-cards.md docs/zh-CN/t3-cards.md; do [ -e "$p" ] && echo "$p"; done || true
  ) > "$SCAN_TMP/t3_paths" &

  (
    scan_text "$TARGET" "" \
      't3\.codes|T3 Code|zeno-runner-t3|runner-t3|t3_runner|t3_coding_session|auto_t3_proposals|t3_bin|t3_base_dir|t3_models|t3-workspace|T3CODE_HOME|zeno_propose_t3_session|T3ApprovalCard|T3ModelPicker|/api/proposals/t3|/api/t3/|backend/src/t3\.rs' \
      export_public.sh verify_export.sh | head -20 || true
  ) > "$SCAN_TMP/t3_text" &

  (
    cd "$TARGET"
    for p in backend/src/voice desktop/native/zeno-speech \
      desktop/scripts/build-speech-helper.mjs web/src/private web/tests/dictation.test.mjs web/tests/dictationKeys.test.mjs mobile/src/private \
      desktop/src/main/permissions.ts \
      desktop/src/tests/permissions.test.ts; do [ -e "$p" ] && echo "$p"; done || true
  ) > "$SCAN_TMP/voice_paths" &

  (
    # Public edition must carry zero voice (speech) sources, strings, docs or permissions. Unrelated uses of the
    # word are allow-listed per file: "Invoice" test data, "in the owner's (own) voice" (reply-draft schema and
    # prompt), the WeChat "[voice]" / "[Voice]" placeholders, WeCom "voice" message payloads, and "invoices" in chat rules.
    # The tone of reply drafts (docs/design/reply-voice.md) is public and also called "voice": its names are allowed
    # everywhere, and any "voice" in the files that hold only this feature.
    VOICE_RE='[Vv]oice|VOICE|gemini-api|NSMicrophone'
    scan_text "$TARGET" "" "$VOICE_RE" export_public.sh | perl -ne '
      s#^\./##;
      my ($file, $line_no, $text) = split(/:/, $_, 3);
      next unless defined $text;
      $text =~ s/[Rr]eply[_-]voice|[Dd]raftVoice|VoiceInfo|voice(?:Person|Mixed|Workspace)|unvoiced|draft\.(?:h\.)?voice|owner'\''s (?:own )?voice|voice: None|voice\?: DraftVoice//g;
      if ($file eq "backend/src/brain/triage.rs") { $text =~ s/Invoice//g; }
      elsif ($file eq "mobile/src/i18n.ts") { $text =~ s/rewritten in your voice//g; }
      elsif ($file eq "backend/src/signals.rs") { $text =~ s/"\[voice\]"//g; }
      elsif ($file eq "backend/src/search.rs") { $text =~ s/"\[Voice\]"//g; }
      elsif ($file eq "backend/src/sync/wecom_ws.rs") { $text =~ s/"voice"//g; }
      elsif ($file =~ m{^scripts/prompts/[^/]+/chat_rules\.md$}) { $text =~ s/invoices//g; }
      elsif ($file eq "backend/src/reply_voice.rs"
          || $file eq "backend/src/draft_compose.rs"
          || $file eq "backend/src/outbox.rs"
          || $file eq "docs/design/reply-voice.md"
          || $file eq "web/src/components/ask/DraftVoiceNote.tsx"
          || $file eq "mobile/src/screens/chat/DraftBox.tsx"
          || $file eq "mobile/src/logic/drafts.ts"
          || $file eq "mobile/src/logic/drafts.test.ts") { $text =~ s/[Vv]oice//g; }
      if ($text =~ /[Vv]oice|VOICE|gemini-api|NSMicrophone/) {
        print "$file:$line_no:" . (split(/:/, $_, 3))[2];
        last if ++$n >= 20;
      }
    ' || true
  ) > "$SCAN_TMP/voice_text" &
fi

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

if [ "$EDITION" = "public" ]; then
  VAULT_PATHS="$(cat "$SCAN_TMP/vault_paths")"
  VAULT_TEXT="$(cat "$SCAN_TMP/vault_text")"
  if [ -n "$VAULT_PATHS" ] || [ -n "$VAULT_TEXT" ]; then
    echo "EXPORT FAILED — private WeChat snapshot sources or references in the export:" >&2
    [ -n "$VAULT_PATHS" ] && echo "$VAULT_PATHS" >&2
    [ -n "$VAULT_TEXT" ] && echo "$VAULT_TEXT" >&2
    echo "Mark them export-ignore (.gitattributes private-only block) or remove the references." >&2
    exit 1
  fi
  WORD_HITS="$(cat "$SCAN_TMP/word_hits")"
  if [ -n "$WORD_HITS" ]; then
    echo "EXPORT FAILED — a private tool is named in the public export:" >&2
    echo "$WORD_HITS" >&2
    echo "Mark the files export-ignore (.gitattributes private-only block) or remove the references." >&2
    exit 1
  fi
  T3_PATHS="$(cat "$SCAN_TMP/t3_paths")"
  T3_TEXT="$(cat "$SCAN_TMP/t3_text")"
  if [ -n "$T3_PATHS" ] || [ -n "$T3_TEXT" ]; then
    echo "EXPORT FAILED — private T3 runner sources or T3 Code references in the public export:" >&2
    [ -n "$T3_PATHS" ] && echo "$T3_PATHS" >&2
    [ -n "$T3_TEXT" ] && echo "$T3_TEXT" >&2
    echo "Keep T3 integration inside the private-only block or remove public T3 references." >&2
    exit 1
  fi
  VOICE_PATHS="$(cat "$SCAN_TMP/voice_paths")"
  VOICE_TEXT="$(cat "$SCAN_TMP/voice_text")"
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
  [ -n "$ZIP_HITS" ] && printf '%s\n' "$ZIP_HITS" >&2
  echo "Nothing was committed in $TARGET. Fix the sources, then re-export into an empty dir." >&2
  exit 1
fi
echo "Leak scan: clean"

if [ "$NO_GIT" = 0 ]; then
  cd "$TARGET" && git init -q && git add -A
  GIT_AUTHOR_NAME="${EXPORT_GIT_NAME:-Zeno}" GIT_AUTHOR_EMAIL="${EXPORT_GIT_EMAIL:-zeno@example.com}" \
  GIT_COMMITTER_NAME="${EXPORT_GIT_NAME:-Zeno}" GIT_COMMITTER_EMAIL="${EXPORT_GIT_EMAIL:-zeno@example.com}" \
    git commit -q -m "Initial $EDITION release"
  echo "Initialized fresh repository with one commit in $TARGET"
fi
