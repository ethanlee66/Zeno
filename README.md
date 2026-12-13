<div align="center">

<img src="docs/assets/zeno-logo.png" width="96" height="96" alt="Zeno logo" />

# Zeno

**A local-first personal AI chief of staff.**

Pull work and life signals onto your own machine, isolate them by domain, triage them with your own AI engine over local MCP, and keep every external action behind explicit human approval.

<p>
  <a href="LICENSE"><img src="https://img.shields.io/badge/License-Apache_2.0-blue.svg?style=flat-square" alt="Apache 2.0 License" /></a>
  <img src="https://img.shields.io/badge/Rust-%E2%89%A5_1.89-orange.svg?style=flat-square&logo=rust" alt="Rust >= 1.89" />
  <img src="https://img.shields.io/badge/Node.js-%E2%89%A5_20-339933.svg?style=flat-square&logo=node.js&logoColor=white" alt="Node.js >= 20" />
  <img src="https://img.shields.io/badge/Platform-macOS_First_%7C_Linux_Experimental-lightgrey.svg?style=flat-square" alt="Platform: macOS First, Linux Experimental" />
  <img src="https://img.shields.io/badge/MCP-stdio_%26_HTTP-6E56CF.svg?style=flat-square" alt="MCP Ready" />
  </p>

<p>
  <strong>English</strong> · <a href="README.zh-CN.md">简体中文</a>
</p>

<p>
  <a href="#highlights">Highlights</a> ·
  <a href="#console-tour">Screenshots</a> ·
  <a href="#architecture">Architecture</a> ·
  <a href="#quick-start">Quick Start</a> ·
  <a href="#ai-engines">AI Engines</a> ·
  <a href="#security-model">Security</a> ·
  <a href="#documentation">Docs</a>
</p>

</div>

<br />

<div align="center">
  <img src="docs/assets/console-today-en.png" alt="Zeno Console — Today Focus view" width="100%" />
  <p><em>Today Focus cockpit — prioritized decisions, domain pills, suggested next steps, and one-click Approve / Later / Reject.</em></p>
</div>

---

## Highlights

Zeno collects signals from **Feishu/Lark, GitLab, GitHub, CNB, DingTalk, IMAP/Exchange mail, local Git repositories, and WeChat queue drops** onto your own machine, stores them in **strictly isolated domains** (e.g. *Work* / *Side project* / *Personal*), and turns them into plain Markdown todos and a structured daily brief. An AI engine of your choice (**Claude Code, Antigravity, Codex CLI, OpenCode, or an HTTP Fast Brain**) triages through a local MCP server — and **every external write waits for your explicit approval**.

<table>
  <tr>
    <td width="50%" valign="top">
      <h3>🗂️ Local-First Source of Truth</h3>
      <p>Plain files on your machine (<code>todos/*.md</code>, <code>briefs/*.md</code>, <code>inbox/</code>, <code>state/</code>). Nothing leaves your device except the AI engine calls you explicitly configure.</p>
    </td>
    <td width="50%" valign="top">
      <h3>🔒 Strict Domain Isolation</h3>
      <p>Each domain has its own inbox, todo file, and collectors. Local MCP tools enforce a single explicit domain and refuse cross-domain or domain-less requests.</p>
    </td>
  </tr>
  <tr>
    <td width="50%" valign="top">
      <h3>📥 Read-Only Multi-Channel Collectors</h3>
      <p>Feishu/Lark (via <code>lark-cli</code>), GitLab, GitHub, CNB, DingTalk, mail (IMAP &amp; Exchange EWS), local Git activity, and WeChat queue drops (JSON / JSONL / Markdown / TXT).</p>
    </td>
    <td width="50%" valign="top">
      <h3>✅ Human-in-the-Loop Approval</h3>
      <p>Approve, reject, or snooze items in the keyboard-driven <em>Today</em> view. Approval unlocks local, read-only preparation only — outbound writes are confirmed again.</p>
    </td>
  </tr>
  <tr>
    <td width="50%" valign="top">
      <h3>📰 Structured Daily Brief</h3>
      <p>Headline, key takeaways, needs-decision queue, team &amp; business FYI, risk &amp; waiting radar, timeline, and engineering pulse — rendered from a structured JSON sidecar.</p>
    </td>
    <td width="50%" valign="top">
      <h3>⚡ Event-Driven Triage &amp; Extras</h3>
      <p>Zero-token prescreen, file watch, and Feishu event stream wake the AI only when new signals arrive. Optional reminders, long-term memory, pluggable task session runners (Codex CLI, OpenCode, AGY, external plugins), and a verification-first coding loop.</p>
    </td>
  </tr>
</table>

> **Platform support:** **macOS first** (Electron tray desktop app, Keychain, system calendar, PDFKit). **Linux is experimental** for the backend, CLIs, and web console (tokens via environment variables, `pdftotext` from poppler for PDF attachments; no desktop app or calendar). **Windows is not supported.**

---

## Console Tour

<table>
  <tr>
    <td width="50%" valign="top">
      <img src="docs/assets/console-brief-en.png" alt="Zeno Daily Brief" width="100%" />
      <p align="center"><strong>Daily Brief</strong> — Headline, needs-decision summary, team FYI, and risk radar across domains.</p>
    </td>
    <td width="50%" valign="top">
      <img src="docs/assets/console-ask-en.png" alt="Ask Zeno Drawer" width="100%" />
      <p align="center"><strong>Ask Zeno</strong> — Private cross-domain chat with per-action permission cards for anything risky.</p>
    </td>
  </tr>
  <tr>
    <td colspan="2" valign="top">
      <p align="center">
        <img src="docs/assets/console-settings-en.png" alt="Domains and Sources Settings" width="85%" />
      </p>
      <p align="center"><strong>Domains &amp; Sources Settings</strong> — Visual editors for domains, collectors, AI engines, memory, and background services with English / 简体中文 UI.</p>
    </td>
  </tr>
</table>

---

## Architecture

```mermaid
flowchart LR
    subgraph Sources["External Signals (Read-Only)"]
        S1["Feishu · DingTalk · WeChat Queue"]
        S2["GitHub · GitLab · CNB · Local Git"]
        S3["IMAP · Exchange EWS Mail"]
    end

    subgraph Local["Your Machine (Local-First)"]
        C["zeno-sync & Event Router<br/>(0-Token Prescreen)"]
        D[("Isolated Data Root<br/>~/ZenoData<br/>inbox/ · todos/ · briefs/ · memory/")]
        M["Local MCP Server<br/>(zeno-mcp · single-domain guard)"]
        UI["React Console (:3721)<br/>& macOS Desktop App"]
    end

    subgraph AI["Your Chosen AI Engine"]
        E["Claude Code · Antigravity<br/>Codex · OpenCode · Fast Brain"]
    end

    S1 & S2 & S3 --> C
    C --> D
    D <--> M
    M <--> E
    D <--> UI
    UI -. "Explicit Human Approval" .-> E
```

---

## What Works with Zero Integrations

You don't need to connect any external service to get value right away:

- **Console** — Browse and edit todos per domain in the keyboard-driven *Today* view.
- **Plain Markdown Todos** — Human-readable files you can also edit in any editor (format in [`todos/README.md`](todos/README.md)).
- **Quick Add** — Press `N` anywhere in the console to add a todo.
- **Queue Drop** — Save any text into `inbox/wechat/queue/` (e.g. `pbpaste > inbox/wechat/queue/client-chat.md`); see [`inbox/wechat/README.md`](inbox/wechat/README.md).
- **Ask Zeno** — Needs only a locally logged-in Claude Code or Antigravity CLI, or a Fast Brain HTTP endpoint.
- **Daily Briefs** — Written by your AI engine via the `zeno_write_brief` MCP tool from whatever is in your inbox and todos.

---

## Quick Start

**Requirements:** macOS or Linux, **Rust ≥ 1.89** (`backend/Cargo.toml`, pinned in `rust-toolchain.toml`), **Node.js ≥ 20**, and **pnpm** (`corepack enable`). `lark-cli` is only required if you enable Feishu.

### 1. Try Demo Mode in 60 Seconds

```bash
git clone <repo-url> zeno && cd zeno
./scripts/bootstrap.sh                          # checks toolchain, builds backend + console (--skip-web, --demo)
backend/target/release/zeno-server --demo       # explore with fictional data at http://127.0.0.1:3721
```

Demo mode runs on a throwaway data root (`$TMPDIR/zeno-demo`; `--reset` re-seeds, `--locale en|zh-CN` picks language) with three sample domains, todos, today's brief, and queued messages. All collectors are off and AI auto-triage is paused — nothing is fetched or billed.

### 2. Run with Your Own Data

**Your data always lives outside the code checkout.** Config, todos, briefs, inbox snapshots, memory, and `state/` reside in a separate *data folder*, resolved in this order:
`ZENO_ROOT` (or `--root`) → legacy checkout holding `config/domains.json` → `~/ZenoData`.

<details>
<summary><strong>Option A: macOS Desktop App (Recommended)</strong></summary>

1. Launch `Zeno.app` (see [desktop/README.md](desktop/README.md) to build/install).
2. On first launch it asks for your data folder (default `~/ZenoData`, reused silently if `config/domains.json` already exists) and initializes it.
3. Switch folders anytime from the tray menu's **Data folder…** item, and manage all background services from the tray.

</details>

<details>
<summary><strong>Option B: CLI &amp; Web Console</strong></summary>

```bash
backend/target/release/zeno-runtime init-root --root ~/ZenoData   # skeleton dirs, starter memory, CLAUDE.local.md, managed CLAUDE.md
ZENO_ROOT=~/ZenoData backend/target/release/zeno-server           # open http://127.0.0.1:3721 → first-run welcome
export ZENO_ROOT=~/ZenoData PATH="$PWD/backend/target/release:$PATH"
zeno-domains                                                      # print the domain map and config errors
zeno-sync                                                         # incremental collection (--only <domain|wechat|feishu>)
zeno-status                                                       # status panel
```

`init-root` writes a Zeno-managed `CLAUDE.md` (with `AGENTS.md` / `GEMINI.md` pointers) into your data folder and keeps it synced with templates; delete its first marker line to take manual ownership. `CLAUDE.local.md` is yours — put your identity, aliases, and deployment facts there.

</details>

Next, pick an AI engine in **Settings → AI engine**, and optionally install the desktop app or `launchd` agents to run background services ([docs/background-services.md](docs/background-services.md)). Switch the UI language in Settings (or set `locale` in `config/runtime.json`).

---

## AI Engines

`config/brain.json` (or **Settings → AI engine**) selects how Zeno wakes an AI: a local CLI run headlessly with the local `zeno-mcp` mounted and scoped to one domain (recommended), a generic webhook, or paused. Sandboxed one-shot jobs pick the configured CLI when supported, then Fast Brain (text-only jobs, opt-in via `allow_oneshot_fallback`).

| Capability | Claude Code | Antigravity (`agy`) | Codex CLI | OpenCode / Custom | Fast Brain Fallback |
| --- | :---: | :---: | :---: | :---: | :---: |
| Memory consolidation / eval / reply drafts | ✅ No tools | ✅ No tools | ✅ Commands off | ❌ | ✅ Opt-in |
| Single-domain one-shot triage | ✅ Fresh session | ✅ Reuses daily session | ✅ Fresh session | ❌ Full triage | ❌ |
| Coding-loop independent review (read-only) | ✅ Worktree only, secrets denied | ✅ Worktree only | ⚠️ Read-only sandbox shell | ❌ | ❌ |

**Ask Zeno** chat runs on Claude Code (per-action approval), Antigravity (read-only, all commands denied), or Fast Brain; Codex / OpenCode / custom CLIs are used for background triage only. **Claude Code or `agy` is recommended.** Details: [docs/ai-engines.md](docs/ai-engines.md).

---

## Configuration Overview

Real config files live in your data folder (paths below are relative to `ZENO_ROOT`); the repository ships `*.example.*` templates only. Most files are editable directly in **Settings** with versioned saves, automatic backups to `state/backups/`, and atomic writes.

<details>
<summary><strong>View all configuration files</strong></summary>

| File | Purpose |
| --- | --- |
| `config/domains.json` | Domains: id, label, aliases, color, inbox dir, isolation, default domain |
| `config/sources.json` | Collectors per domain (`feishu` / `gitlab` / `github` / `cnb` / `dingtalk` / `mail`) and the WeChat queue switch; templates ship `enabled: false` |
| `inbox/wechat/buckets.json` | WeChat chat-name / content rules → bucket → domain |
| `config/events.json` | Prescreen, your aliases, schedules, Feishu streams, task session cards, coding loop |
| `config/brain.json` | AI engine (local CLI / webhook / Fast Brain) |
| `config/runtime.json` | Proxy, extra `PATH`, time zones, `locale` (`zh-CN` / `en`, empty = auto), `task_runner` |
| `config/projects.yaml` | Optional project profiles for the AI |
| `memory/SOUL.md`, `memory/MEMORY.md` | Persona and long-term memory (copy from `*.example.md`) |
| `CLAUDE.local.md` | Your deployment facts for agents (copy from `CLAUDE.local.example.md`) |

</details>

Secrets never go into config files — only the Keychain service name (`keychain_service`) or environment variable name (`env_var`). Full guide: [docs/configuration.md](docs/configuration.md).

---

## Security Model

1. **Read-only collection** — Collectors only read external channels; WeChat messages arrive only through files you drop into the queue.
2. **Human in the loop** — External writes are listed under the brief's needs-decision section and executed only after you say yes; "Approve" in the console authorizes local / read-only preparation only.
3. **Strict domain isolation** — Separate inbox, todos, and collectors per domain; MCP tools require exactly one domain.
4. **No credential leaks** — Tokens live in Keychain or environment variables and are never printed or logged.

Agents that can write code (task session cards, coding-loop rework) start only after explicit approval. See [SECURITY.md](SECURITY.md).

---

## MCP Integration

- **stdio**: command `/abs/path/to/zeno/backend/target/release/zeno-mcp`, args `--root /abs/path/to/data`
- **Streamable HTTP**: `POST http://127.0.0.1:3721/mcp` while the console is running
- **Surface**: server name `zeno`, tools `zeno_*` (todos, domain map, briefs, decisions, inbox, history search, memory …), resources `zeno://...`. Tools touching domain data require a single explicit domain.
- **Agent manuals**: data root holds managed `CLAUDE.md` (from [`templates/root/`](templates/root/en/CLAUDE.md), with `AGENTS.md` / `GEMINI.md` pointers) and your `CLAUDE.local.md`. The repo's own [`CLAUDE.md`](CLAUDE.md) is a contributor guide. A Gemini/Antigravity skill is in [`integrations/gemini-skill/`](integrations/gemini-skill/README.md).

---

## Documentation

| Topic | Page |
| --- | --- |
| Configuration: domains, collectors, WeChat buckets, console settings | [docs/configuration.md](docs/configuration.md) |
| AI engines, event router, sandboxed one-shot | [docs/ai-engines.md](docs/ai-engines.md) |
| Ask Zeno chat and its permission model | [docs/ask-zeno.md](docs/ask-zeno.md) |
| Task session cards & auto-drafting | [docs/task-sessions.md](docs/task-sessions.md) |
| Pluggable coding & task runners | [docs/coding-runners.md](docs/coding-runners.md) |
| Verification-first coding loop | [docs/coding-loop.md](docs/coding-loop.md) |
| Background services: desktop app or launchd | [docs/background-services.md](docs/background-services.md) |
| Desktop app | [desktop/README.md](desktop/README.md) |
| Upgrading from the pre-rename version | [docs/MIGRATING.md](docs/MIGRATING.md) |
| Design notes (memory, mail, coding loop) | [docs/design/](docs/design/) |
| Contributing · Security · Changelog | [CONTRIBUTING.md](CONTRIBUTING.md) · [SECURITY.md](SECURITY.md) · [CHANGELOG.md](CHANGELOG.md) |

---

## License

[Apache License 2.0](LICENSE), copyright Zeno contributors (see [NOTICE](NOTICE)).
