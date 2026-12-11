# Changelog

All notable changes to this project are documented here. The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/); the project has not published a versioned release yet.

## [Unreleased]

Preparation for the first public release.

### Changed

- **Renamed the project to Zeno**, with backward compatibility: backend binaries are `zeno-*`, MCP server `zeno`, tools `zeno_*`, resources `zeno://…`, environment variables `ZENO_*`. Previous names are still accepted (MCP tool calls, resources, prompts, environment variables, Keychain service names, optional binary symlinks via `legacy_aliases`). See [docs/MIGRATING.md](docs/MIGRATING.md).
- **Engine-agnostic sandboxed one-shot**: memory consolidation, memory eval, reply drafts, single-domain triage and the coding-loop reviewer run on the configured local CLI (Claude Code, Codex, Antigravity) with per-engine sandboxing, falling back to Fast Brain for text-only jobs when `allow_oneshot_fallback` is enabled. The reviewer engine value is now `readonly` (`agy_readonly` still accepted).
- **Owner-specific hardcoding removed**; every collector in the shipped example configs is disabled (`enabled: false`), with placeholder domains Work / Side project / Personal.
- Documentation reorganized: English README and agent manual with Chinese counterparts (`README.zh-CN.md`, `docs/zh-CN/`); advanced topics moved to `docs/`.
- **Data root separate from the code directory**: the data root is `--root` / `ZENO_ROOT`, else a checkout that already holds `config/domains.json` (legacy single-dir setups), else `~/ZenoData`. Web assets, the calendar helper and sibling binaries come from the code directory (`ZENO_CODE_DIR` override). Example configs are embedded in the binary. The agent manual moved to `templates/root/{en,zh-CN}/CLAUDE.md` and is written into the data root as a managed `CLAUDE.md` (plus `AGENTS.md` / `GEMINI.md` pointers); agents call bare `zeno-sync` / `zeno-status` / `zeno-domains`. New `zeno-runtime init-root`. The repository `CLAUDE.md` is now a contributor guide.
- **Personal data is no longer versioned**: config, todos, memory, `CLAUDE.local.md` and the WeChat bucket file were removed from the index (`git rm --cached`) and `.gitignore` now covers every data-root path (non-example `config/*.json`, `config/projects.yaml`, `config/leak_patterns.txt`, `todos/*.md`, `memory/*.md`, `briefs/`, `state/`, `inbox/`, `.agents/`, root `AGENTS.md` / `GEMINI.md`, `skills/local/`, databases). Setup no longer copies templates into the checkout; see [docs/MIGRATING.md](docs/MIGRATING.md) to move a single-directory install to `~/ZenoData`.
- Desktop first launch reuses an existing `~/ZenoData` that already holds `config/domains.json` without asking and saves it as `dataRoot`.
- `GET /api/overview` on a fresh data root (no `config/domains.json`) returns an empty overview with `first_run: true` instead of HTTP 500.

### Added

- **Internationalization (zh-CN / en)**: console UI, desktop menus, notifications, Feishu cards and backend messages; language switch in Settings, stored as `locale` in `config/runtime.json` (auto-detected when empty).
- **Language-neutral briefs and todos**: brief schema v3 records `lang`; Markdown headings come from a zh-CN / en table; the needs-decision section is recognized as `【待确认】` or `Needs decision`; todo `来源：` / `Source:` prefixes are interchangeable; new todo files use locale-specific section titles while existing files are never rewritten.
- `CONTRIBUTING.md`, `SECURITY.md`, this changelog, and GitHub issue / PR templates.
- **Export editions and release sync**: `scripts/export_public.sh --edition public|private` (private keeps the WeChat snapshot sources and Markdown `zeno:private` blocks), a hard personal-data path denylist in both editions, leak patterns from `--patterns` / `$ZENO_ROOT` / the checkout with `--require-patterns`; `scripts/verify_export.sh --edition private` also builds, tests and lints with `--features wechat-vault`; new `scripts/sync_public.sh <clone>` exports, verifies and commits `Sync from private <sha>` into a local clone (never pushes).
- **Five-minute onboarding**: `scripts/bootstrap.sh` (toolchain checks + builds), `zeno-server --demo` (fictional data in a throwaway root, collectors off, AI auto-triage paused; `demo` / `first_run` flags in `GET /api/config`), `rust-toolchain.toml`, GitHub Actions CI (Linux + macOS), and ad-hoc signing fallback in `desktop/scripts/install-macos.mjs` when no certificate is installed.
