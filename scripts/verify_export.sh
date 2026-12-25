#!/bin/bash
# Export the working tree (uncommitted changes included) to a temp dir and prove it builds on its own.
# Usage: scripts/verify_export.sh [--keep] [--edition public|private] [--patterns <file>] [--require-patterns]
#                                 [--tree <dir>] [--quick] [--release] [--fresh|--no-cache] [--local|--remote]
#   --edition private  export the private edition (private-only sources included) and additionally build, test
#                      and lint with --all-features (every private cargo feature); the default-feature build is
#                      still checked.
#   --tree <dir>       verify an already exported tree (as scripts/sync_public.sh does) instead of exporting
#   --quick            run all export/leak/legacy guards, pi-worker build, web build, cargo clippy and cargo
#                      build --bins, skipping cargo test execution
#   --release          also run cargo build --locked --release (off by default; dev --bins + clippy + test
#                      verify every target without spending minutes on throwaway release codegen)
#   --fresh            ignore and reset the persistent edition-isolated verification cache
#   --local            force local cargo (skip remote rcargo wrapper even if installed)
#   --remote           require remote rcargo wrapper (default auto-detects rcargo when installed & reachable)
set -uo pipefail

T0="$(date +%s)"
KEEP=0; EDITION="public"; EXPORT_ARGS=(); TREE=""; QUICK=0; WITH_RELEASE=0; FRESH=0
CARGO_MODE="${ZENO_VERIFY_CARGO:-auto}"
while [ $# -gt 0 ]; do
  case "$1" in
    --keep) KEEP=1 ;;
    --edition) EDITION="${2:-}"; shift ;;
    --edition=*) EDITION="${1#--edition=}" ;;
    --patterns) EXPORT_ARGS+=(--patterns "${2:-}"); shift ;;
    --patterns=*) EXPORT_ARGS+=(--patterns "${1#--patterns=}") ;;
    --require-patterns) EXPORT_ARGS+=(--require-patterns) ;;
    --tree) TREE="${2:-}"; shift ;;
    --tree=*) TREE="${1#--tree=}" ;;
    --quick) QUICK=1 ;;
    --release) WITH_RELEASE=1 ;;
    --fresh|--no-cache) FRESH=1 ;;
    --local) CARGO_MODE="local" ;;
    --remote) CARGO_MODE="remote" ;;
    *) echo "usage: $0 [--keep] [--edition public|private] [--patterns <file>] [--require-patterns] [--tree <dir>] [--quick] [--release] [--fresh|--no-cache] [--local|--remote]" >&2; exit 2 ;;
  esac
  shift
done
case "$EDITION" in public|private) ;; *) echo "--edition must be public or private" >&2; exit 2 ;; esac
case "$CARGO_MODE" in auto|local|remote) ;; *) echo "ZENO_VERIFY_CARGO must be auto, local, or remote" >&2; exit 2 ;; esac

CODE_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
WORK="$(mktemp -d "${TMPDIR:-/tmp}/zeno-verify-export.XXXXXX")"
OUT="$WORK/export"
if [ -n "$TREE" ]; then
  [ -d "$TREE/backend" ] || { echo "not an exported tree: $TREE" >&2; rm -rf "$WORK"; exit 2; }
  OUT="$(cd "$TREE" && pwd)"
fi

LOCK_DIR=""
cleanup() {
  [ -n "$LOCK_DIR" ] && rm -rf "$LOCK_DIR" 2>/dev/null || true
  if [ "$KEEP" = 1 ] && [ -z "$TREE" ]; then
    echo "Kept: $OUT"
    rm -rf "$WORK/logs" "$WORK/target" "$WORK/stage" 2>/dev/null || true
  else
    rm -rf "$WORK"
  fi
}
trap cleanup EXIT

mkdir -p "$WORK/logs"

RESULTS=(); FAILED=0
step() {
  local name="$1"; shift
  local s0 s1
  s0="$(date +%s)"
  echo "==> $name"
  if "$@"; then
    s1="$(date +%s)"
    RESULTS+=("PASS  $name ($((s1 - s0))s)")
  else
    s1="$(date +%s)"
    RESULTS+=("FAIL  $name ($((s1 - s0))s)")
    FAILED=1
  fi
}

export_tree() {
  local extra=()
  [ "$KEEP" = 0 ] && extra+=(--no-git)
  bash "$CODE_DIR/scripts/export_public.sh" --worktree --edition "$EDITION" \
    ${EXPORT_ARGS[@]+"${EXPORT_ARGS[@]}"} ${extra[@]+"${extra[@]}"} "$OUT"
}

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
  local raw hits
  if [ "${ZENO_NO_RG:-0}" != 1 ] && command -v rg >/dev/null 2>&1; then
    raw="$(cd "$OUT" && rg --no-config -n -i --hidden --no-ignore --with-filename --color=never \
      --glob '!.git/**' --glob '!**/node_modules/**' --glob '!web/dist/**' --glob '!pi-worker/dist/**' \
      -e jarvis . 2>/dev/null || true)"
  else
    raw="$(cd "$OUT" && grep -rnIi --exclude-dir=.git --exclude-dir=node_modules jarvis . || true)"
  fi
  [ -z "$raw" ] && return 0
  hits="$(printf '%s\n' "$raw" | LEGACY_ALLOW_LIST="$(IFS=:; printf '%s' "${LEGACY_ALLOW_FILES[*]}")" \
    LEGACY_TOKENS="$LEGACY_ALLOW_TOKENS" perl -ne '
      BEGIN { %allow = map { $_ => 1 } split(/:/, $ENV{LEGACY_ALLOW_LIST}); $tok = $ENV{LEGACY_TOKENS}; }
      s#^\./##;
      my ($file, $line_no, $text) = split(/:/, $_, 3);
      next unless defined $text;
      next if $allow{$file};
      $text =~ s/$tok//g;
      if ($text =~ /jarvis/i) {
        print "$file:$line_no:" . (split(/:/, $_, 3))[2];
        last if ++$n >= 40;
      }
    ')"
  if [ -n "$hits" ]; then
    echo "Legacy name outside the allow-list (scripts/verify_export.sh):" >&2
    echo "$hits" >&2
    return 1
  fi
}

# Prepare an edition-isolated verification workspace. Keeping a separate tree + target dir per edition
# preserves Cargo/pnpm caches across runs while never sharing build state with the private checkout.
# When a remote `rcargo` wrapper is available (auto or --remote), Rust build artifacts live on the remote
# build host (0 bytes of local target/ storage) under a stable per-edition directory name (`export-<edition>`).
USE_CACHE=0
STAGE="$OUT"
STAMP_DIR=""
LOCAL_TARGET_DIR="$WORK/target"
CACHE_ROOT="${ZENO_VERIFY_CACHE_DIR:-${XDG_CACHE_HOME:-$HOME/.cache}/zeno-export-verify}"
CACHE_DIR="$CACHE_ROOT/$EDITION"
if [ "$FRESH" = 0 ] && command -v rsync >/dev/null 2>&1; then
  mkdir -p "$CACHE_ROOT"
  # Acquire per-edition lock with stale-PID recovery; fall back to temp workspace if busy.
  if mkdir "$CACHE_DIR.lock" 2>/dev/null; then
    echo "$$" > "$CACHE_DIR.lock/pid"
    LOCK_DIR="$CACHE_DIR.lock"
  elif [ -f "$CACHE_DIR.lock/pid" ] && ! kill -0 "$(cat "$CACHE_DIR.lock/pid" 2>/dev/null || echo 0)" 2>/dev/null; then
    rm -rf "$CACHE_DIR.lock"
    if mkdir "$CACHE_DIR.lock" 2>/dev/null; then
      echo "$$" > "$CACHE_DIR.lock/pid"
      LOCK_DIR="$CACHE_DIR.lock"
    fi
  fi
  if [ -n "$LOCK_DIR" ]; then
    USE_CACHE=1
    STAGE="$CACHE_DIR/export-$EDITION"
    LOCAL_TARGET_DIR="$CACHE_DIR/target"
    STAMP_DIR="$CACHE_DIR/stamps"
  else
    echo "NOTE: verification cache busy for $EDITION edition; falling back to temp workspace." >&2
  fi
elif [ "$FRESH" = 1 ]; then
  if [ "$CARGO_MODE" != "local" ] && command -v rcargo >/dev/null 2>&1 && [ -d "$CACHE_DIR/export-$EDITION" ]; then
    (cd "$CACHE_DIR/export-$EDITION" && rcargo --clean >/dev/null 2>&1 || true)
  fi
  rm -rf "$CACHE_DIR" 2>/dev/null || true
fi

# Resolve remote vs local cargo lazily (only when a Rust step misses its stamp, so cached runs need zero SSH).
CARGO_BACKEND=""
resolve_cargo_backend() {
  [ -n "$CARGO_BACKEND" ] && return 0
  if [ "$CARGO_MODE" = "local" ]; then
    CARGO_BACKEND="local"
    return 0
  fi
  if command -v rcargo >/dev/null 2>&1; then
    if rcargo --status >/dev/null 2>&1; then
      CARGO_BACKEND="remote"
      echo "==> rust backend: remote (rcargo)"
      return 0
    fi
  fi
  if [ "$CARGO_MODE" = "remote" ]; then
    echo "VERIFY FAILED — --remote requested, but rcargo is missing or remote host is unreachable." >&2
    return 1
  fi
  CARGO_BACKEND="local"
  return 0
}

# Compute deterministic SHA-256 hashes of each component's inputs in $STAGE for content-addressed caching.
PI_HASH=""; PI_LOCK_HASH=""; WEB_HASH=""; WEB_LOCK_HASH=""; BE_COMPILE_HASH=""; BE_TEST_HASH=""
compute_hashes() {
  [ "$USE_CACHE" = 1 ] && command -v node >/dev/null 2>&1 || return 0
  local node_ver rustc_ver clippy_ver
  node_ver="$(node -v 2>/dev/null || echo unknown)"
  rustc_ver="$(rustc -vV 2>/dev/null | tr '\n' ' ' || echo unknown)"
  clippy_ver="$(cargo clippy --version 2>/dev/null || echo unknown)"
  eval "$(STAGE_DIR="$STAGE" NODE_VER="$node_ver" RUSTC_VER="$rustc_ver" CLIPPY_VER="$clippy_ver" EDITION_VAL="$EDITION" node -e '
    const fs = require("node:fs");
    const path = require("node:path");
    const crypto = require("node:crypto");
    const root = process.env.STAGE_DIR;
    const EXCLUDE_DIRS = new Set([".git", "node_modules", "dist", "target"]);
    function walk(rel, out, skipExtra) {
      const full = path.join(root, rel);
      let st;
      try { st = fs.lstatSync(full); } catch { return; }
      if (st.isDirectory()) {
        const entries = fs.readdirSync(full).sort();
        for (const name of entries) {
          if (EXCLUDE_DIRS.has(name)) continue;
          if (skipExtra && skipExtra(name)) continue;
          walk(path.join(rel, name), out, skipExtra);
        }
      } else {
        out.push({ rel, st });
      }
    }
    function hashPaths(paths, extra, skipExtra) {
      const files = [];
      for (const p of paths) walk(p, files, skipExtra);
      files.sort((a, b) => (a.rel < b.rel ? -1 : a.rel > b.rel ? 1 : 0));
      const h = crypto.createHash("sha256");
      h.update(String(extra || ""));
      for (const { rel, st } of files) {
        h.update("\0F\0" + rel + "\0" + (st.mode & 0o777) + "\0");
        const full = path.join(root, rel);
        if (st.isSymbolicLink()) h.update("L:" + fs.readlinkSync(full));
        else h.update(fs.readFileSync(full));
      }
      return h.digest("hex");
    }
    const pi = hashPaths(["pi-worker"], process.env.NODE_VER);
    const piLock = hashPaths(["pi-worker/pnpm-lock.yaml"], process.env.NODE_VER);
    const web = hashPaths(["web"], process.env.NODE_VER, (n) => n.endsWith(".tsbuildinfo"));
    const webLock = hashPaths(["web/pnpm-lock.yaml"], process.env.NODE_VER);
    const beCompile = hashPaths(
      ["backend", "scripts/prompts", "templates", "config", "memory", "CLAUDE.local.example.md", "todos/README.md", "rust-toolchain.toml"],
      process.env.EDITION_VAL + "\0" + process.env.RUSTC_VER + "\0" + process.env.CLIPPY_VER
    );
    const beTest = crypto.createHash("sha256").update(beCompile + "\0" + pi).digest("hex");
    console.log(`PI_HASH=${pi}`);
    console.log(`PI_LOCK_HASH=${piLock}`);
    console.log(`WEB_HASH=${web}`);
    console.log(`WEB_LOCK_HASH=${webLock}`);
    console.log(`BE_COMPILE_HASH=${beCompile}`);
    console.log(`BE_TEST_HASH=${beTest}`);
  ')"
}

stamp_matches() {
  local key="$1" expected="$2"
  [ "$USE_CACHE" = 1 ] && [ -n "$expected" ] && [ -f "$STAMP_DIR/$key" ] && [ "$(cat "$STAMP_DIR/$key")" = "$expected" ]
}
stamp_write() {
  local key="$1" value="$2"
  [ "$USE_CACHE" = 1 ] && [ -n "$value" ] || return 0
  printf '%s' "$value" > "$STAMP_DIR/$key.tmp.$$" && mv -f "$STAMP_DIR/$key.tmp.$$" "$STAMP_DIR/$key"
}

cargo_in() {
  local sub="$1"; shift
  resolve_cargo_backend || return 1
  if [ "$CARGO_BACKEND" = "remote" ]; then
    # Run inside $STAGE with a relative manifest path so rcargo syncs the isolated export root
    # and keeps target/ entirely on the remote build host.
    (
      cd "$STAGE"
      unset CARGO_TARGET_DIR
      CARGO_PROFILE_DEV_DEBUG=0 RCARGO_INCREMENTAL=1 \
        rcargo "$sub" --manifest-path backend/Cargo.toml "$@"
    )
  else
    mkdir -p "$LOCAL_TARGET_DIR"
    CARGO_TARGET_DIR="$LOCAL_TARGET_DIR" CARGO_PROFILE_DEV_DEBUG=0 \
      cargo "$sub" --manifest-path "$STAGE/backend/Cargo.toml" "$@"
  fi
}

# Cached step runner (foreground): skips execution when content hash matches the last PASS stamp.
cached_step() {
  local name="$1" key="$2" hash="$3"; shift 3
  if stamp_matches "$key" "$hash"; then
    RESULTS+=("PASS  $name (cached)")
    echo "==> $name [cached]"
    return 0
  fi
  local s0 s1
  s0="$(date +%s)"
  echo "==> $name"
  if "$@"; then
    s1="$(date +%s)"
    stamp_write "$key" "$hash"
    RESULTS+=("PASS  $name ($((s1 - s0))s)")
  else
    s1="$(date +%s)"
    RESULTS+=("FAIL  $name ($((s1 - s0))s)")
    FAILED=1
  fi
}

# The backend's Fast Brain tests spawn the bundled Node worker (pi-worker/dist, gitignored): build it first.
pi_worker_build() {
  if ! (stamp_matches "pi-worker-lock" "$PI_LOCK_HASH" && [ -f "$STAGE/pi-worker/node_modules/.modules.yaml" ]); then
    pnpm --dir "$STAGE/pi-worker" install --frozen-lockfile || return 1
    stamp_write "pi-worker-lock" "$PI_LOCK_HASH"
  fi
  pnpm --dir "$STAGE/pi-worker" build
}

web_build() {
  if ! (stamp_matches "web-lock" "$WEB_LOCK_HASH" && [ -f "$STAGE/web/node_modules/.modules.yaml" ]); then
    (cd "$STAGE/web" && pnpm install --frozen-lockfile) || return 1
    stamp_write "web-lock" "$WEB_LOCK_HASH"
  fi
  (cd "$STAGE/web" && pnpm build)
}

if [ -z "$TREE" ]; then step "export + leak scan" export_tree; else echo "Verifying exported tree: $OUT"; fi
[ "$FAILED" = 0 ] && step "legacy-name guard" legacy_name_guard

if [ "$FAILED" = 0 ]; then
  if [ "$USE_CACHE" = 1 ]; then
    mkdir -p "$STAGE" "$STAMP_DIR"
    # Checksum sync without -t preserves mtimes of unchanged files even across fresh git archive exports.
    rsync -rlpc --delete \
      --exclude='/.git' \
      --exclude='/pi-worker/node_modules' --exclude='/pi-worker/dist' \
      --exclude='/web/node_modules' --exclude='/web/dist' \
      --exclude='/web/tsconfig.tsbuildinfo' \
      "$OUT/" "$STAGE/"
    compute_hashes
  elif [ -n "$TREE" ]; then
    # Keep caller-supplied --tree pristine even when running --fresh or when the cache is busy.
    STAGE="$WORK/stage"
    mkdir -p "$STAGE"
    if command -v rsync >/dev/null 2>&1; then
      rsync -a --exclude='/.git' "$OUT/" "$STAGE/"
    else
      cp -R "$OUT/." "$STAGE/"
    fi
  fi

  # Run pi-worker build and web build in parallel with Rust verification.
  PI_PID=""
  if stamp_matches "pi-worker" "$PI_HASH" && [ -f "$STAGE/pi-worker/dist/zeno-pi-worker.mjs" ]; then
    echo "PASS  pi-worker build (cached)" > "$WORK/logs/pi.result"
    echo 0 > "$WORK/logs/pi.rc"
  else
    (
      s0="$(date +%s)"
      if pi_worker_build > "$WORK/logs/pi.log" 2>&1; then
        s1="$(date +%s)"
        stamp_write "pi-worker" "$PI_HASH"
        echo "PASS  pi-worker build ($((s1 - s0))s)" > "$WORK/logs/pi.result"
        echo 0 > "$WORK/logs/pi.rc"
      else
        s1="$(date +%s)"
        echo "FAIL  pi-worker build ($((s1 - s0))s)" > "$WORK/logs/pi.result"
        echo 1 > "$WORK/logs/pi.rc"
      fi
    ) &
    PI_PID=$!
  fi

  WEB_PID=""
  if stamp_matches "web" "$WEB_HASH" && [ -f "$STAGE/web/dist/index.html" ]; then
    echo "PASS  web build (cached)" > "$WORK/logs/web.result"
    echo 0 > "$WORK/logs/web.rc"
  else
    (
      s0="$(date +%s)"
      if web_build > "$WORK/logs/web.log" 2>&1; then
        s1="$(date +%s)"
        stamp_write "web" "$WEB_HASH"
        echo "PASS  web build ($((s1 - s0))s)" > "$WORK/logs/web.result"
        echo 0 > "$WORK/logs/web.rc"
      else
        s1="$(date +%s)"
        echo "FAIL  web build ($((s1 - s0))s)" > "$WORK/logs/web.result"
        echo 1 > "$WORK/logs/web.rc"
      fi
    ) &
    WEB_PID=$!
  fi

  cached_step "cargo clippy -D warnings" "cargo-clippy" "$BE_COMPILE_HASH" \
    cargo_in clippy --locked --all-targets -- -D warnings
  cached_step "cargo build --bins" "cargo-bins" "$BE_COMPILE_HASH" \
    cargo_in build --locked --bins
  if [ "$WITH_RELEASE" = 1 ]; then
    cached_step "cargo build --release" "cargo-release" "$BE_COMPILE_HASH" \
      cargo_in build --locked --release
  fi

  # Wait for pi-worker before running backend tests (Fast Brain tests spawn pi-worker/dist).
  [ -n "$PI_PID" ] && wait "$PI_PID" || true
  PI_RC="$(cat "$WORK/logs/pi.rc" 2>/dev/null || echo 1)"
  RESULTS+=("$(cat "$WORK/logs/pi.result" 2>/dev/null || echo "FAIL  pi-worker build")")
  if [ "$PI_RC" != 0 ]; then
    FAILED=1
    echo "==> pi-worker build FAILED:" >&2
    cat "$WORK/logs/pi.log" >&2 || true
  fi

  TEST_EXTRA=()
  if [ -n "${ZENO_VERIFY_TEST_THREADS:-}" ]; then
    TEST_EXTRA=(-- --test-threads="$ZENO_VERIFY_TEST_THREADS")
  elif [ "$(uname -s)" = "Darwin" ]; then
    # Cap test threads on macOS to avoid APFS/subprocess spawn contention flaking short timeouts.
    TEST_EXTRA=(-- --test-threads=4)
  fi

  if [ "$QUICK" = 0 ] && [ "$PI_RC" = 0 ]; then
    cached_step "cargo test" "cargo-test" "$BE_TEST_HASH" cargo_in test --locked ${TEST_EXTRA[@]+"${TEST_EXTRA[@]}"}
  elif [ "$QUICK" = 1 ]; then
    RESULTS+=("SKIP  cargo test (--quick)")
  fi

  if [ "$EDITION" = "private" ]; then
    # All features = every private-only feature (WeChat snapshot, private runner plugins, ...) the private export carries.
    cached_step "cargo clippy -D warnings (all features)" "cargo-clippy-all" "$BE_COMPILE_HASH" \
      cargo_in clippy --locked --all-targets --all-features -- -D warnings
    cached_step "cargo build --bins (all features)" "cargo-bins-all" "$BE_COMPILE_HASH" \
      cargo_in build --locked --bins --all-features
    if [ "$WITH_RELEASE" = 1 ]; then
      cached_step "cargo build --release (all features)" "cargo-release-all" "$BE_COMPILE_HASH" \
        cargo_in build --locked --release --all-features
    fi
    if [ "$QUICK" = 0 ] && [ "$PI_RC" = 0 ]; then
      cached_step "cargo test (all features)" "cargo-test-all" "$BE_TEST_HASH" \
        cargo_in test --locked --all-features ${TEST_EXTRA[@]+"${TEST_EXTRA[@]}"}
    elif [ "$QUICK" = 1 ]; then
      RESULTS+=("SKIP  cargo test (all features) (--quick)")
    fi
  fi

  [ -n "$WEB_PID" ] && wait "$WEB_PID" || true
  WEB_RC="$(cat "$WORK/logs/web.rc" 2>/dev/null || echo 1)"
  RESULTS+=("$(cat "$WORK/logs/web.result" 2>/dev/null || echo "FAIL  web build")")
  if [ "$WEB_RC" != 0 ]; then
    FAILED=1
    echo "==> web build FAILED:" >&2
    cat "$WORK/logs/web.log" >&2 || true
  fi
fi

T1="$(date +%s)"
echo; echo "== verify_export summary ($EDITION edition, $((T1 - T0))s) =="
printf '%s\n' "${RESULTS[@]}"
if [ "$FAILED" = 0 ]; then echo "RESULT: PASS"; else echo "RESULT: FAIL"; fi
exit "$FAILED"
