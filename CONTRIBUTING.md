# Contributing to Zeno

Thanks for your interest! Zeno handles private messages and can trigger agents with write access, so changes are reviewed with security in mind. Please read [SECURITY.md](SECURITY.md) and the agent rules in [templates/root/en/CLAUDE.md](templates/root/en/CLAUDE.md) first ([CLAUDE.md](CLAUDE.md) is the guide for coding agents working on this repository).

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
node scripts/check-guardrails.mjs
node scripts/check-leaks.mjs      # see "Pushing safely"
cargo fmt --manifest-path backend/Cargo.toml --check
cargo clippy --locked --manifest-path backend/Cargo.toml --all-targets -- -D warnings
cargo test --locked --manifest-path backend/Cargo.toml
(cd web && pnpm build)            # tsc -b + vite build
(cd web && pnpm check:i18n)       # counts hard-coded CJK strings outside web/src/i18n
(cd desktop && pnpm test)
```

## Conventions

- **i18n**: every user-visible console string goes through `web/src/i18n` with both `zh-CN` and `en` entries (the `en` messages are type-checked against `zh-CN`). Don't add literal UI text in components; `pnpm check:i18n` must not report new hits. Backend user-facing messages use `backend/src/base/i18n.rs`.
- **Console UI**: follow [`web/AGENTS.md`](web/AGENTS.md) (type scale, colors, components from `web/src/components/ui/`, no native form controls).
- **Human-in-the-loop and attribution are invariants**: new collectors stay read-only towards external services, every external write goes through an approval, every record names the workspace it belongs to, and unattended runs stay bound to one workspace.
- **Secrets**: only Keychain service names or environment variable names in config; never log token values.
- **Stable formats**: todo task lines, inline tokens (`due:` / `snooze:` / `status:`) and source IDs are parsed by the console — keep backward compatibility, including both zh-CN and en headings.
- **Names**: MCP tools are `zeno_*`; legacy names are accepted only at the compatibility sites listed in [docs/MIGRATING.md](docs/MIGRATING.md).
- Keep commits focused and use conventional prefixes (`feat:`, `fix:`, `docs:`, `refactor:` …). Update `CHANGELOG.md` under *Unreleased* for user-visible changes.

## Never commit data files

Your own config, todos, inbox snapshots, memory, `state/`, `CLAUDE.local.md` and any databases belong in your data folder (default `~/ZenoData`, see [docs/configuration.md](docs/configuration.md)), never in the repository. `.gitignore` covers the usual paths, and the [push check](#pushing-safely) refuses them; if `git status` ever shows such a file, move it to your data folder instead of committing it. Example and starter files (`*.example.*`, `todos/README.md`) are the only versioned config.

## Pushing safely

Zeno is developed in the open. Every commit you push is public at once and for good: its message, your name and address, and everything it adds, even if a later commit removes it again. Let git check your commits before they leave your machine, once per clone:

```bash
git config core.hooksPath .githooks
git config user.email "<id>+<login>@users.noreply.github.com"   # your address from github.com/settings/emails
```

If you also work on branches or worktrees older than the hook, use the absolute path of `.githooks` in a checkout that has it: git silently skips a hook it cannot find.

The hook runs `scripts/check-leaks.mjs` on the commits and tags about to be pushed and refuses the push on a hit. CI repeats the check, but by then the commits are public. To run it yourself after committing:

```bash
node scripts/check-leaks.mjs                     # commits that are not on origin yet
node scripts/check-leaks.mjs origin/main..HEAD   # any range
node scripts/check-leaks.mjs --tree              # all files of HEAD
```

It looks for home directories, private keys, data files and databases, links to absolute paths, and addresses other than GitHub's noreply ones. It does not know your name, your company or your tokens. Put those in `config/leak_patterns.txt` in your data folder, one POSIX extended regular expression per line; the file stays on your machine. A line `allow-email: <address>` accepts an address you want to be public. `git config zeno.requireLeakPatterns true` makes the hook refuse to push without the file.

- **After a hit**, change the commit that has it (`git commit --amend`, `git rebase -i`); another commit on top does not help. The output names the commit, file and line, and hides the text.
- **For an intended hit**, use a placeholder (`/Users/you/`, `someone@example.com`). If the text has to stay, add it to `EXCEPTIONS` in `scripts/check-leaks.mjs`, where it is reviewed with your change.
- **If something did get out**, treat it as known: revoke the token or key first, then tell the maintainers ([SECURITY.md](SECURITY.md)).

## Reporting bugs and proposing features

Use the GitHub issue templates. For security issues **do not open a public issue** — see [SECURITY.md](SECURITY.md).
