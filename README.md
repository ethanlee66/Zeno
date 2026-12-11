# Zeno — a local-first personal AI chief of staff

**English** | [简体中文](README.zh-CN.md)

Zeno pulls your work and life signals — Feishu/Lark, GitLab, GitHub, CNB, DingTalk, IMAP/Exchange mail, local Git repositories and WeChat messages you drop into a queue folder — onto your own machine, keeps them in **strictly isolated domains** (e.g. Work / Side project / Personal), and turns them into Markdown todos and a structured daily brief. An AI engine of your choice (Claude Code, Codex, Antigravity, OpenCode, or an HTTP "Fast Brain") does the triage through a local MCP server. **Every external write — sending a message, opening or merging a PR, changing a live config — waits for your explicit approval.**

<!-- TODO: add a console screenshot at docs/assets/console-today.png and reference it here. -->

## Features

- **Local files are the source of truth**: `todos/*.md`, `briefs/*.md`, `inbox/`, `state/`. Nothing leaves the machine except the AI engine calls you configure.
- **Configurable domains** with strict isolation: each domain has its own inbox, todo file and collectors; MCP tools refuse cross-domain or domain-less requests.
- **Read-only collectors**: Feishu/Lark (via `lark-cli`), GitLab, GitHub, CNB, DingTalk, mail (IMAP and Exchange EWS), local Git activity, WeChat queue drop (JSON / JSONL / Markdown / TXT files).
- **Daily brief** (headline, takeaways, needs-decision queue, FYI, risk radar, timeline, engineering pulse) rendered from a structured JSON sidecar.
- **Human-in-the-loop**: approve / reject / snooze in the console's *Today* view; approval only unlocks local, read-only preparation — outbound actions are confirmed again.
- **React console** (`http://127.0.0.1:3721`) with Settings editors for domains, sources, AI engine and services; UI in English or 简体中文.
- **Ask Zeno**: private chat over all your domains, with per-action permission cards for anything risky.
- **Event-driven triage**: zero-token prescreen, file watch and Feishu event stream wake the AI only when there is something new.
- **Optional extras**: reminders from `due:` tokens, long-term memory with nightly consolidation, auto-drafted [T3 Code](https://t3.codes) cards, a verification-first coding loop.
- **macOS desktop app** (Electron tray app) that supervises all background services.

Platform support: **macOS first** (desktop app, Keychain, system calendar, PDFKit). **Linux is experimental** for the backend, CLIs and web console (tokens via environment variables, `pdftotext` from poppler for PDF attachments; no desktop app or calendar). **Windows is not supported.**

## What works with zero integrations

You don't need to connect any external service to get value:

- **Console** — browse and edit todos per domain, keyboard-driven *Today* view.
- **Todos** — plain Markdown files you can also edit by hand (format in [`todos/README.md`](todos/README.md)).
- **Quick Add** — press `N` in the console to add a todo.
- **Queue drop** — save any text as a file in `inbox/wechat/queue/` (e.g. `pbpaste > inbox/wechat/queue/client-chat.md`); see [`inbox/wechat/README.md`](inbox/wechat/README.md).
- **Ask Zeno** — needs only a locally logged-in Claude Code or Antigravity CLI, or a Fast Brain HTTP endpoint.
- **Briefs** — written by the AI engine through the `zeno_write_brief` MCP tool from whatever is in your inbox and todos.

## Quick start

Requirements: macOS or Linux, Rust ≥ 1.89 (`backend/Cargo.toml`; verified with the version pinned in `rust-toolchain.toml`), Node.js ≥ 20 and pnpm (`corepack enable`). `lark-cli` only if you enable Feishu.

```bash
git clone <repo-url> zeno && cd zeno
./scripts/bootstrap.sh                          # checks the toolchain, builds backend + console (--skip-web, --demo)
backend/target/release/zeno-server --demo       # explore with fictional data, open http://127.0.0.1:3721
```

Demo mode runs on a throwaway data root (`$TMPDIR/zeno-demo`, `--reset` re-seeds, `--locale en|zh-CN`): three sample domains, todos, today's brief and queued chat messages, with every collector off and AI auto-triage paused, so nothing is fetched or billed. When you're ready, run `backend/target/release/zeno-server` and open http://127.0.0.1:3721 — a fresh data folder shows a **first-run welcome screen** that walks you through creating your config.

**Your data lives outside the checkout.** Config, todos, briefs, inbox snapshots, memory and `state/` go in a separate *data folder*, resolved in this order: `ZENO_ROOT` (or `--root`) → a legacy checkout that already holds `config/domains.json` → `~/ZenoData`. Never copy config into the code directory; the repository only ships templates.

- **Desktop app**: on first launch it asks for the data folder (default `~/ZenoData`, reused silently if it already holds `config/domains.json`) and initializes it; the tray's **Data folder…** item switches later.
- **CLI**: create the folder, then let the console's first-run welcome (or **Settings → Domains & sources**) write `config/domains.json`:

```bash
backend/target/release/zeno-runtime init-root --root ~/ZenoData   # skeleton dirs, starter memory, CLAUDE.local.md, managed CLAUDE.md
ZENO_ROOT=~/ZenoData backend/target/release/zeno-server           # open http://127.0.0.1:3721 → first-run welcome
export ZENO_ROOT=~/ZenoData PATH="$PWD/backend/target/release:$PATH"
zeno-domains                                                      # print the domain map and config errors
zeno-sync                                                         # incremental collection (--only <domain|wechat|feishu>)
zeno-status                                                       # status panel
```

`init-root` writes a Zeno-managed `CLAUDE.md` (with `AGENTS.md` / `GEMINI.md` pointers) into the data folder and keeps it in sync with the templates; delete its first marker line to take ownership. `CLAUDE.local.md` is yours — put your identity, aliases and deployment facts there. See [docs/configuration.md](docs/configuration.md).

Then pick an AI engine in **Settings → AI engine**, and optionally install the desktop app to run background services ([docs/background-services.md](docs/background-services.md)). Switch the UI language in Settings (or set `locale` in `config/runtime.json`).

## AI engines

`config/brain.json` (or **Settings → AI engine**) selects how Zeno wakes an AI: a local CLI run headlessly with the local `zeno-mcp` mounted and scoped to one domain (recommended), a generic webhook, or paused. Sandboxed one-shot jobs (memory consolidation, memory eval, reply drafts, single-domain triage, coding-loop review) pick the configured CLI when supported, then Fast Brain (text-only jobs, and only if `allow_oneshot_fallback` is enabled — it sends private memory to an HTTP API).

| Capability | Claude Code | Antigravity (agy) | Codex CLI | OpenCode / custom | Fast Brain fallback |
| --- | --- | --- | --- | --- | --- |
| Memory consolidation / memory eval / reply drafts | ✅ no tools | ✅ no tools | ✅ command tools disabled | ❌ | ✅ (opt-in) |
| Single-domain one-shot triage | ✅ (no session reuse) | ✅ (reuses the day's session) | ✅ (no session reuse) | ❌ (full triage run) | ❌ |
| Coding-loop independent review (read-only) | ✅ worktree only, secret paths denied | ✅ worktree only | ⚠️ read-only sandbox shell, can read the whole disk | ❌ | ❌ |

Ask Zeno chat runs on Claude Code (per-action approval), Antigravity (read-only, all commands denied) or Fast Brain; Codex / OpenCode / custom CLIs are used for background triage only. **Claude Code or agy is recommended.** Sandboxing details per engine: [docs/ai-engines.md](docs/ai-engines.md).

## Configuration overview

Real config files live in your data folder (paths below are relative to it); the repository only ships `*.example.*` templates. Most of them are also editable in the console's Settings (versioned saves, automatic backups to `state/backups/`, atomic writes).

| File | Purpose |
| --- | --- |
| `config/domains.json` | Domains: id, label, aliases, color, inbox dir, isolation, default domain |
| `config/sources.json` | Collectors per domain (feishu / gitlab / github / cnb / dingtalk / mail) and the WeChat queue switch; all templates ship `enabled: false` |
| `inbox/wechat/buckets.json` | WeChat chat-name / content rules → bucket → domain |
| `config/events.json` | Prescreen, your aliases, schedules, Feishu streams, T3 cards, coding loop |
| `config/brain.json` | AI engine (local CLI / webhook / Fast Brain) |
| `config/runtime.json` | Proxy, extra PATH, time zones, `locale` (`zh-CN` / `en`, empty = auto) |
| `config/projects.yaml` | Optional project profiles for the AI |
| `memory/SOUL.md`, `memory/MEMORY.md` | Persona and long-term memory (copy from `*.example.md`) |
| `CLAUDE.local.md` | Your deployment facts for agents (copy from `CLAUDE.local.example.md`) |

Secrets never go into config files — only the Keychain service name (`keychain_service`) or environment variable name (`env_var`). Full guide: [docs/configuration.md](docs/configuration.md).

## Security model

1. **Read-only collection** — collectors only read external channels; WeChat messages arrive only through files you drop into the queue.
2. **Human in the loop** — external writes are listed under the brief's needs-decision section and executed only after you say yes; "approved" in the console authorizes local / read-only preparation only.
3. **Strict domain isolation** — separate inbox, todos and collectors per domain; MCP tools require exactly one domain.
4. **No credential leaks** — tokens live in the Keychain or environment variables and are never printed.

Agents that can write code (T3 cards, coding-loop rework) start only after explicit approval. See [SECURITY.md](SECURITY.md).

## MCP

- stdio: command `/abs/path/to/zeno/backend/target/release/zeno-mcp`, args `--root /abs/path/to/data`.
- Streamable HTTP: `POST http://127.0.0.1:3721/mcp` while the console is running.
- Server name `zeno`, tools `zeno_*` (todos, domain map, briefs, decisions, inbox, history search, memory …), resources `zeno://...`. Tools touching domain data require a single explicit domain.
- Agent rules live in the data root: `CLAUDE.md` (managed by Zeno from [`templates/root/`](templates/root/en/CLAUDE.md); `AGENTS.md` / `GEMINI.md` point to it) and `CLAUDE.local.md` (your deployment facts). The repository's own [`CLAUDE.md`](CLAUDE.md) is a contributor guide. A Gemini/Antigravity skill is in [`integrations/gemini-skill/`](integrations/gemini-skill/README.md).

## Documentation

| Topic | Page |
| --- | --- |
| Configuration: domains, collectors, WeChat buckets, console settings | [docs/configuration.md](docs/configuration.md) |
| AI engines, event router, sandboxed one-shot | [docs/ai-engines.md](docs/ai-engines.md) |
| Ask Zeno chat and its permission model | [docs/ask-zeno.md](docs/ask-zeno.md) |
| Auto-drafted T3 Code cards | [docs/t3-cards.md](docs/t3-cards.md) |
| Verification-first coding loop | [docs/coding-loop.md](docs/coding-loop.md) |
| Background services: desktop app or launchd | [docs/background-services.md](docs/background-services.md) |
| Desktop app | [desktop/README.md](desktop/README.md) |
| Upgrading from the pre-rename version | [docs/MIGRATING.md](docs/MIGRATING.md) |
| Design notes (memory, mail, coding loop) | [docs/design/](docs/design/) |
| Contributing / security / changes | [CONTRIBUTING.md](CONTRIBUTING.md) · [SECURITY.md](SECURITY.md) · [CHANGELOG.md](CHANGELOG.md) |

## License

[Apache License 2.0](LICENSE), copyright Zeno contributors (see [NOTICE](NOTICE)).
