# Developing Zeno with an AI coding agent

This file is for working **on the Zeno code**. The operating manual Zeno's own agents follow at runtime is not here:
it lives in `templates/root/{en,zh-CN}/CLAUDE.md`, is embedded in the backend and written into each data root as a
managed `CLAUDE.md` (plus `AGENTS.md` / `GEMINI.md` pointers). Edit the templates, not a data root copy.

## Layout

- `backend/` — Rust crate `zeno`: library in `src/`, binaries in `src/bin/` (`zeno-server`, `zeno-mcp`, `zeno-sync`,
  `zeno-status`, `zeno-domains`, `zeno-event-router`, `zeno-runtime`). Integration tests in `backend/tests/`.
- `web/` — console (React + Vite), served by `zeno-server` from `web/dist`. UI rules: `web/AGENTS.md`.
- `desktop/` — Electron app (`Zeno.app`) that supervises the backend services.
- `pi-worker/` — Node worker (pi-agent-core / pi-ai) that runs Ask Zeno's Fast Brain chat, spawned by `backend/src/chat/pi.rs`.
  Its bundle `pi-worker/dist` is gitignored: build it before running the backend from a checkout.
- `scripts/prompts/{zh-CN,en}/` — LLM prompts embedded at build time (`backend/build.rs`).
- `templates/root/` — managed agent manuals; `config/*.example.*`, `memory/*.example.md`, `CLAUDE.local.example.md`
  — templates embedded in the binary (examples are code; they are never read from a data root).
- `docs/` — user docs (English) with `docs/zh-CN/` translations; `docs/design/` design notes.

Code dir and data root are separate: data comes from `--root` / `ZENO_ROOT`, else a checkout holding
`config/domains.json` (legacy single-dir setup), else `~/ZenoData`. `zeno-runtime init-root` sets a data root up.

## Build and test

```bash
cd backend && cargo build --release
cd backend && cargo test
cd backend && cargo test --all-features                # private builds only (every private-only feature)
cd backend && cargo clippy --all-targets -- -D warnings
cd web && npm run build && node scripts/check-i18n.mjs
cd desktop && npm test
pnpm --dir pi-worker install --frozen-lockfile && pnpm --dir pi-worker test   # also builds pi-worker/dist
```

Run `zeno-server --demo` (fictional data in `$TMPDIR/zeno-demo`) or point `ZENO_ROOT` at a temp dir to try changes.
Tests must use temp roots (`tempfile`, `util::test_root()`), never the checkout or a real data root.
Prompt snapshot tests live in `backend/tests/fixtures/prompts_zh/`; regenerate with `ZENO_WRITE_PROMPT_SNAPSHOTS=1`
only when a prompt change is intended.

## i18n rules

- Every user-visible console string goes through `web/src/i18n` with both `zh-CN` and `en` entries;
  `check-i18n.mjs` must not report new hits.
- Prompts change in both `scripts/prompts/zh-CN/` and `scripts/prompts/en/`; short fragments in `backend/src/prompts.rs`.
- Output contracts are never translated: JSON field names, `due:` / `snooze:` / `status:` tokens, `[NEW]`, P0–P3,
  source-id formats, and both zh-CN and en todo headings stay parseable.

## Invariants

- Strict domain isolation and human-in-the-loop for every external write (see the agent manual in `templates/root/`).
- Never print or log tokens, cookies or key material; config holds only Keychain service / env var names.
- Never commit data files: `inbox/`, `todos/*.md`, `memory/*.md`, `state/`, real `config/*.json`,
  `CLAUDE.local.md`. Ship template changes as `*.example.*` or under `templates/`.
- MCP tools are `zeno_*`; pre-rename tool names are accepted only in `backend/src/legacy.rs` (see `docs/MIGRATING.md`).
- Conventional commit prefixes (`feat:`, `fix:`, `docs:` …); note user-visible changes in `CHANGELOG.md`.
