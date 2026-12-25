# Contributing to Zeno

Thanks for your interest! Zeno handles private messages and can trigger agents with write access, so changes are reviewed with security and domain isolation in mind. Please read [SECURITY.md](SECURITY.md) and the agent rules in [templates/root/en/CLAUDE.md](templates/root/en/CLAUDE.md) first ([CLAUDE.md](CLAUDE.md) is the guide for coding agents working on this repository).

## Development setup

| Tool | Version |
| --- | --- |
| Rust / Cargo | ≥ 1.89 (`rust-version` in `backend/Cargo.toml`; edition 2024) |
| Node.js + pnpm | current LTS Node; pnpm for `web/` and `desktop/` (lockfiles are committed) |
| macOS | needed for the desktop app, Keychain and calendar; backend / console also build on Linux (experimental) |

```bash
cargo build --locked --release --manifest-path backend/Cargo.toml
(cd web && pnpm install && pnpm build)
backend/target/release/zeno-server        # http://127.0.0.1:3721
(cd web && pnpm dev)                      # Vite dev server on 127.0.0.1:5173, proxied to 3721
(cd desktop && pnpm install && pnpm dev)  # Electron app against the current checkout
```

Use synthetic data only. Never commit anything from `inbox/`, `todos/*.md`, `memory/*.md`, `state/` or real config files — `.gitignore` excludes them; ship changes to templates as `*.example.*`.

## Checks before opening a PR

```bash
cargo fmt --manifest-path backend/Cargo.toml --check
cargo clippy --locked --manifest-path backend/Cargo.toml --all-targets -- -D warnings
cargo test --locked --manifest-path backend/Cargo.toml
(cd web && pnpm build)            # tsc -b + vite build
(cd web && pnpm check:i18n)       # counts hard-coded CJK strings outside web/src/i18n
(cd desktop && pnpm test)
```

The optional Cargo feature `wechat-vault` is for private builds only (its sources are not part of the public release) and is off by default — don't build with `--all-features`.

## Conventions

- **i18n**: every user-visible console string goes through `web/src/i18n` with both `zh-CN` and `en` entries (the `en` messages are type-checked against `zh-CN`). Don't add literal UI text in components; `pnpm check:i18n` must not report new hits. Backend user-facing messages use `backend/src/i18n.rs`.
- **Console UI**: follow [`web/AGENTS.md`](web/AGENTS.md) (type scale, colors, components from `web/src/components/ui/`, no native form controls).
- **Domain isolation and human-in-the-loop are invariants**: new tools or collectors must require a single explicit domain, stay read-only towards external services, and route every external write through an approval.
- **Secrets**: only Keychain service names or environment variable names in config; never log token values.
- **Stable formats**: todo task lines, inline tokens (`due:` / `snooze:` / `status:`) and source IDs are parsed by the console — keep backward compatibility, including both zh-CN and en headings.
- **Names**: MCP tools are `zeno_*`; legacy names are accepted only at the compatibility sites listed in [docs/MIGRATING.md](docs/MIGRATING.md).
- Keep commits focused and use conventional prefixes (`feat:`, `fix:`, `docs:`, `refactor:` …). Update `CHANGELOG.md` under *Unreleased* for user-visible changes.

## Never commit data files

Your own config, todos, inbox snapshots, memory, `state/`, `CLAUDE.local.md` and any databases belong in your data folder (default `~/ZenoData`, see [docs/configuration.md](docs/configuration.md)), never in the repository. `.gitignore` covers the usual paths, and the export scripts refuse to publish them; if `git status` ever shows such a file, move it to your data folder instead of committing it. Example and starter files (`*.example.*`, `todos/README.md`) are the only versioned config.

## For maintainers: editions and releases

Zeno is developed in a private repository and published as two editions: **private** (adds the local WeChat snapshot, `wechat-vault`) and **public** (everything else). Paths in the private-only block of `.gitattributes`, Markdown sections between `zeno:private-begin` / `zeno:private-end` HTML comments, and source lines between the same markers written as whole-line comments (`//`, `#`, or `{/* */}` in JSX) exist only in the private edition.

- `bash scripts/verify_export.sh [--edition private] [--quick] [--release] [--fresh] [--local|--remote]` exports the current working tree (including uncommitted changes) to a temporary directory, runs the path denylist, leak scan and legacy-name guard, then builds, tests, lints (also with `--all-features` for the private edition) and builds the console inside an edition-isolated verification cache (`~/.cache/zeno-export-verify/<edition>`, reset with `--fresh`). If an `rcargo` remote wrapper is installed and reachable, Rust builds automatically offload to it (zero local `target/` storage; force local with `--local`). Pass `--quick` to skip `cargo test` execution while keeping all privacy/leak/legacy guards and compile/clippy/web checks; pass `--release` to also run `cargo build --release`.
- `bash scripts/export_public.sh [--edition public|private] [--require-patterns] [--no-git] <empty dir>` produces a copy via `git archive HEAD` with fresh history and fails on personal-data paths or leak hits. Owner-specific leak patterns come from `--patterns <file>`, `$ZENO_ROOT/config/leak_patterns.txt` or `config/leak_patterns.txt`.
- **Releases go through `bash scripts/sync_public.sh <clone dir> [--edition public|private] [--quick] [--release] [--fresh] [--local|--remote]`**: it exports `HEAD` with `--require-patterns`, verifies the export, mirrors it into a local clone of the target repository (`rsync --delete`, the clone's `.git` untouched) and commits `Sync from private <sha>`. It never pushes — review the commit, then push yourself.

## Reporting bugs and proposing features

Use the GitHub issue templates. For security issues **do not open a public issue** — see [SECURITY.md](SECURITY.md).
