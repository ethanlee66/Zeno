#!/usr/bin/env bash
# One-shot setup for a fresh checkout (macOS / Linux): checks the toolchain, builds the Rust backend (release)
# and the web console. Never creates or overwrites anything under config/ — the console's first-run screen does that.
#
# Usage: scripts/bootstrap.sh [--demo] [--skip-web]
#   --demo      start `zeno-server --demo` (fictional data in a throwaway root) after building
#   --skip-web  skip the web console build (pnpm install + build)
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
DEMO=0
SKIP_WEB=0
for arg in "$@"; do
  case "$arg" in
    --demo) DEMO=1 ;;
    --skip-web) SKIP_WEB=1 ;;
    -h|--help) sed -n '2,7p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
    *) echo "Unknown option: $arg (see --help)" >&2; exit 2 ;;
  esac
done

case "$(uname -s)" in
  Darwin|Linux) ;;
  *) echo "Unsupported OS: $(uname -s) (macOS or Linux only)" >&2; exit 1 ;;
esac

fail() { echo "✗ $*" >&2; exit 1; }
ok() { echo "✓ $*"; }
# version_ge A B: true when dotted version A >= B.
version_ge() { [ "$(printf '%s\n%s\n' "$2" "$1" | sort -t. -k1,1n -k2,2n -k3,3n | head -n1)" = "$2" ]; }

cd "$ROOT"

# --- Rust -------------------------------------------------------------------------------------------------------
RUST_MIN="$(sed -n 's/^rust-version *= *"\([0-9.]*\)".*/\1/p' backend/Cargo.toml | head -n1)"
command -v cargo >/dev/null 2>&1 || fail "cargo not found. Install Rust via https://rustup.rs (rust-toolchain.toml pins the verified version)."
if command -v rustup >/dev/null 2>&1 && ! rustup show active-toolchain >/dev/null 2>&1; then
  echo "Installing the toolchain pinned in rust-toolchain.toml..."
  rustup toolchain install
fi
RUSTC_VER="$(rustc --version | awk '{print $2}' | sed 's/-.*//')"
version_ge "$RUSTC_VER" "$RUST_MIN" || fail "rustc $RUSTC_VER is older than the required $RUST_MIN (backend/Cargo.toml rust-version). Run: rustup update"
ok "rustc $RUSTC_VER (>= $RUST_MIN)"

# --- Node / pnpm -------------------------------------------------------------------------------------------------
echo "Building the Fast Brain chat worker..."
(cd pi-worker && pnpm install --frozen-lockfile && pnpm build)
ok "Pi worker built: pi-worker/dist/zeno-pi-worker.mjs"

if [ "$SKIP_WEB" -eq 0 ]; then
  command -v node >/dev/null 2>&1 || fail "node not found. Install Node.js >= 20 (https://nodejs.org)."
  NODE_VER="$(node --version | sed 's/^v//')"
  version_ge "$NODE_VER" "20.0.0" || fail "Node.js $NODE_VER is older than 20. Please upgrade."
  ok "node $NODE_VER (>= 20)"
  command -v pnpm >/dev/null 2>&1 || fail "pnpm not found. Enable it with: corepack enable   (ships with Node.js), then re-run."
  ok "pnpm $(pnpm --version)"
fi

# --- Build -------------------------------------------------------------------------------------------------------
echo "Building the backend (release)..."
cargo build --locked --release --manifest-path backend/Cargo.toml
ok "backend built: backend/target/release/zeno-server"

if [ "$SKIP_WEB" -eq 0 ]; then
  echo "Building the web console..."
  (cd web && pnpm install --frozen-lockfile && pnpm build)
  ok "web console built: web/dist"
else
  [ -f web/dist/index.html ] || echo "! --skip-web: web/dist is missing, the console page will not load until you build it."
fi

# Data root resolution (same as the backend): ZENO_ROOT → this checkout if it already holds config/domains.json → ~/ZenoData.
if [ -n "${ZENO_ROOT:-}" ]; then DATA_ROOT="$ZENO_ROOT"
elif [ -f config/domains.json ]; then DATA_ROOT="$PWD"
else DATA_ROOT="$HOME/ZenoData"; fi
if [ ! -f "$DATA_ROOT/config/domains.json" ]; then
  CONFIG_NOTE="No config yet in $DATA_ROOT: the console opens a first-run welcome screen that writes config/ there
(create the folder first with: backend/target/release/zeno-runtime init-root --root \"$DATA_ROOT\")."
else
  CONFIG_NOTE="Existing data folder kept as is: $DATA_ROOT"
fi

cat <<EOF

Done. $CONFIG_NOTE

Next steps:
  Explore with fictional data (throwaway root, no AI calls, nothing collected):
    backend/target/release/zeno-server --demo            # add --locale en|zh-CN, --reset to re-seed
  Or set up your own Zeno:
    backend/target/release/zeno-server
  then open http://127.0.0.1:3721
EOF

if [ "$DEMO" -eq 1 ]; then
  echo
  exec backend/target/release/zeno-server --demo
fi
