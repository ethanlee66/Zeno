# Developing Zeno (`CLAUDE.md`)

For working **on Zeno's codebase** (runtime agent manuals live in `templates/root/{en,zh-CN}/CLAUDE.md` — edit templates, never a data-root copy).

## Layout

- `backend/` — Rust crate `zeno` (`src/`, binaries in `src/bin/`, integration tests in `backend/tests/`). Every module is in one of the folders listed in `backend/src/lib.rs`, lowest first; what belongs in a folder is said at the top of its `mod.rs`.
- `web/` — React + Vite console served from `web/dist` (UI rules: `web/AGENTS.md`).
- `desktop/` — Electron app (`Zeno.app`) supervising backend services.
- `pi-worker/` — Node Fast Brain worker (`pi-worker/dist` is gitignored; build before running backend).
- `scripts/prompts/{zh-CN,en}/` — build-time embedded LLM prompts (`backend/build.rs`); `templates/root/`, `config/*.example.*`, `memory/*.example.md` — embedded templates.
- `docs/` — English docs + `docs/zh-CN/` translations; `docs/design/` design notes.
- Code dir and data root are separate (`--root` / `ZENO_ROOT`, else legacy checkout with `config/domains.json`, else `~/ZenoData`). Try changes with `zeno-server --demo` (`$TMPDIR/zeno-demo`); regenerate prompt snapshots in `backend/tests/fixtures/prompts_zh/` with `ZENO_WRITE_PROMPT_SNAPSHOTS=1` only when intended.

## Rules ↔ Automated Guardrails

| Rule | Automated Gate |
|---|---|
| Prompt `zh-CN`/`en` file & `{placeholder}` sync, backend legacy prefix isolation (`backend/src/base/legacy.rs` only), backend non-test file cap (1200 lines + ratchets), backend modules only in the folders of `backend/src`, no folder using a later one + no two backend modules using each other, directly or through others, backend test temp-root isolation, web structured `ToastOptions` tone guard, desktop `i18n.ts` parity & sensitive `console.*` log guard, former project name only at its compatibility sites | `node scripts/check-guardrails.mjs` |
| Web UI design tokens, Radix controls, Tailwind v4 `ring-inset`, `slate-*`/`rounded-2xl`/`useEffect`/timer ratchets | `pnpm --dir web check:ui` |
| No hardcoded CJK strings outside `web/src/i18n` | `node web/scripts/check-i18n.mjs --max 0` |
| Rust lint & compiler warnings | `cargo clippy --locked --manifest-path backend/Cargo.toml --all-targets -- -D warnings` |
| No personal data, secrets, private addresses or removed private code in any commit (message, author, paths, content), also when a later commit removes it | `node scripts/check-leaks.mjs` (unpushed commits; `--tree`: all files), run by `.githooks/pre-push` |

## Build & Test

```bash
node scripts/check-guardrails.mjs
node scripts/check-leaks.mjs                                     # after committing; its tests: node --test scripts/check-leaks.test.mjs
cargo test --manifest-path backend/Cargo.toml
cargo clippy --locked --manifest-path backend/Cargo.toml --all-targets -- -D warnings
pnpm --dir web check:ui && node web/scripts/check-i18n.mjs --max 0 && pnpm --dir web test && pnpm --dir web build
pnpm --dir desktop test
pnpm --dir mobile typecheck && pnpm --dir mobile test            # web/tests/shared: samples the web and phone tests both read
pnpm --dir pi-worker install --frozen-lockfile && pnpm --dir pi-worker test
```

## Non-Mechanizable Red Lines

- **HITL & attribution**: require human approval for every external write, and record every todo, repository, message and memory under the one workspace (config: domain) it belongs to (see `templates/root/`).
- **Secrets hygiene**: never print, log, or persist raw tokens, cookies, or key material anywhere (backend/desktop/config); configs store only Keychain service or env var names.
- **Output contracts**: never translate JSON field names, `due:`/`snooze:`/`status:` tokens, `[NEW]`, P0–P3, or source-id formats; keep both `zh-CN` and `en` todo headings parseable.
- **Developed in public**: a pushed commit is public at once and for good, including its message, author and everything a later commit removes. Never push with `--no-verify`; write commit messages, code and docs without names, paths, accounts or details of real deployments.
- **Repo hygiene**: keep real data files out of git (ship templates as `*.example.*` or under `templates/`); use Conventional Commits (`feat:`, `fix:`, `docs:` …) and note user-visible changes in `CHANGELOG.md`.
