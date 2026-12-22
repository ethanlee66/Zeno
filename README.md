<div align="center">

<img src="docs/assets/zeno-logo.png" width="96" height="96" alt="Zeno logo" />

# Zeno

**A local-first personal agent — don't just track todos, get the work done right inside them.**

Pull chat, mail, and Git signals onto your machine — one zero-config space by default, isolated workspaces only where you need a firewall — distill noise into todos with local rules, and work right inside any todo to inspect context, edit code in on-demand Git worktrees, run tests, preview files, and draft replies — keeping every external action behind your explicit approval.

<p>
  <a href="LICENSE"><img src="https://img.shields.io/badge/License-Apache_2.0-blue.svg?style=flat-square" alt="Apache 2.0 License" /></a>
  <img src="https://img.shields.io/badge/Rust-%E2%89%A5_1.89-orange.svg?style=flat-square&logo=rust" alt="Rust >= 1.89" />
  <img src="https://img.shields.io/badge/Node.js-%E2%89%A5_22.19-339933.svg?style=flat-square&logo=node.js&logoColor=white" alt="Node.js >= 22.19" />
  <img src="https://img.shields.io/badge/Platform-macOS_%7C_Windows_%7C_Linux-lightgrey.svg?style=flat-square" alt="Platform: macOS, Windows, Linux" />
  <img src="https://img.shields.io/badge/MCP-stdio_%26_HTTP-6E56CF.svg?style=flat-square" alt="MCP Ready" />
</p>

<p>
  🌐 <strong>Website: <a href="https://ethanlee66.github.io/Zeno/">ethanlee66.github.io/Zeno</a></strong>
</p>

<p>
  <strong>English</strong> · <a href="README.zh-CN.md">简体中文</a>
</p>

<p>
  <a href="#work-right-inside-every-todo">Work Inside Todos</a> ·
  <a href="#why-zeno">Why Zeno</a> ·
  <a href="#quick-start">Quick Start</a> ·
  <a href="#architecture">Architecture</a> ·
  <a href="#screenshots">Screenshots</a>
</p>

</div>

<br />

<div align="center">
  <img src="docs/assets/console-today-en.png" alt="Zeno Console — Today Focus & Inline Todo Workbench" width="100%" />
  <p><em>Today Focus &amp; Inline Todo Workbench — open any todo to inspect its source message, read and edit code on an on-demand isolated Git worktree branch, run tests, and close the loop with a ready-to-copy reply draft (<code>⌘⇧C</code> / <code>Ctrl+Shift+C</code>).</em></p>
</div>

---

## Work Right Inside Every Todo

In most todo apps, capturing a task is where the tool stops — you still jump back into chat threads for context, switch to a terminal or IDE to do the actual work, and write a reply by hand. In Zeno, **every todo is an isolated, live agent workbench**:

1. **Full context &amp; files already there** — The surrounding conversation window and source attachments (Feishu, WeCom, WeChat, Mail) stay linked to the todo, with built-in inline preview for images, PDFs, Office docs, spreadsheets, Markdown, and code.
2. **Mode-less investigation &amp; coding** — Type directly in the todo's composer: agents read your registered repos (or any local folder you pick) with zero initial Git overhead, and when code changes are needed, check out an isolated Git worktree branch on demand (`zeno_prepare_worktree`) in the same turn to edit files and run tests — without touching your main checkout or breaking native `--resume`.
3. **Compact execution trace &amp; live steering** — Reasoning, file reads/edits, commands, and worktree actions interleave chronologically in a flat single-line trace expandable inline; press `Enter` while running to queue follow-ups, or `⌘/Ctrl+Enter` to interrupt and steer immediately.
4. **Reply drafted, one shortcut to close** — Finished turns draft your outbound reply right inside the todo. Review or tweak it (`E`) and press `⌘⇧C` (`Ctrl+Shift+C` on Windows/Linux) to copy the reply and mark the todo done in one keystroke.

---

## Why Zeno

<table>
  <tr>
    <td width="50%" valign="top">
      <h3>🗂️ Local-First &amp; Lightweight Workspaces</h3>
      <p>Plain files on your machine (<code>todos/*.md</code>, <code>inbox/</code>, <code>memory/</code>). Start with one zero-config default space; add <strong>isolated workspaces</strong> only where needed — they are fenced from each other and from the default space (repos, inbox, todos, memory, notes) while normal spaces share, and local MCP refuses cross-workspace calls from runs and topics bound to one. Fold a workspace back into the default space anytime (merge wizard or <code>zeno-domains merge</code>).</p>
    </td>
    <td width="50%" valign="top">
      <h3>✅ Human-in-the-Loop &amp; Configurable Sandbox</h3>
      <p>Collectors are read-only and tokens stay in macOS Keychain, Windows Credential Manager, or env vars. Agent turns run inside workspace-scoped sandboxes by default while outbound messages, pushes/PRs, and edits to existing notes wait for your explicit approval (<a href="SECURITY.md">Security Model</a>).</p>
    </td>
  </tr>
  <tr>
    <td width="50%" valign="top">
      <h3>🛠️ Inline Todo Workbench &amp; Mode-less Coding</h3>
      <p>Work through any todo inline with full-fidelity message context, inline previews for images / PDFs / Office docs / spreadsheets / code, and one-click reply drafts (<code>⌘⇧C</code> / <code>Ctrl+Shift+C</code>). Agents read workspace repos or any picked local folder directly and check out an isolated Git worktree on demand (<code>zeno_prepare_worktree</code>) without breaking <code>--resume</code>.</p>
    </td>
    <td width="50%" valign="top">
      <h3>💬 Parallel Ask Zeno, Compact Trace &amp; Sub-Agents</h3>
      <p>Run uncapped <a href="docs/ask-zeno.md">Ask Zeno</a> threads in parallel with a unified compact execution trace (interleaved reasoning &amp; tool rows with live duration), persistent FIFO turn queuing (<code>Enter</code> to queue, <code>⌘/Ctrl+Enter</code> to interrupt &amp; steer), conversational setup, and sandboxed sub-agents. Fast Brain chat runs on the bundled Pi worker.</p>
    </td>
  </tr>
  <tr>
    <td width="50%" valign="top">
      <h3>🔌 Bring Your Own AI &amp; Pluggable Runners</h3>
      <p>Triage, chat, and run tasks via <strong>Claude Code (<code>claude</code>), Antigravity (<code>agy</code>), Codex CLI (<code>codex</code>), OpenCode (<code>opencode</code>), Fast Brain (<code>fast</code>)</strong>, or <a href="docs/coding-runners.md"><code>zeno-runner-v1</code> external plugins</a> — with mid-thread engine/model switching, per-runner default models, and sandbox vs. full-access controls.</p>
    </td>
    <td width="50%" valign="top">
      <h3>⚡ Sources &amp; Local Prescreen</h3>
      <p>Every source is a connection in <strong>Settings → Sources</strong> — several GitHub / GitLab / CNB / DingTalk connections per workspace, plus WeChat routing rules by chat name. Local rules, file watch, and event streams (Feishu, WeCom WebSocket, DingTalk, WeChat, Git, Mail) wake your AI only when new signals arrive, distilling noise into Markdown todos with untruncated thread history and attachments.</p>
    </td>
  </tr>
  <tr>
    <td width="50%" valign="top">
      <h3>📓 Personal Memory &amp; Obsidian Vaults</h3>
      <p>The default space's memory is your general personal memory; isolated workspaces keep their own. Normal spaces may share one local Obsidian vault while an isolated workspace gets its own folder (<code>config/notes.json</code>), with incremental full-text search, MCP note tools, one-click export of replies and task deliverables, approval-gated edits to existing notes, and an optional read-only memory mirror.</p>
    </td>
    <td width="50%" valign="top">
      <h3>🏷️ Tags, Themes, Search &amp; Quiet Hours</h3>
      <p><code>#tag</code> labels on todos with filter pills in Today, light / dark / system themes with 4 accent palettes, adjustable list density, a collapsible icon rail with customizable workspace icons, Spotlight-style global search (<code>⌘K</code> / <code>Ctrl+K</code>), do-not-disturb schedules, proxy &amp; timezone controls, and credential-free Markdown / JSON backups.</p>
    </td>
  </tr>
</table>

> **Platform:** **macOS** (`arm64` Electron tray desktop app, Keychain, Apple Calendar, PDFKit), **Windows** (`x64` NSIS installer & standalone `.zip`, Windows Credential Manager, built-in PDF text extraction, no Apple Calendar), and **Linux** (`x64` experimental `AppImage` / `.deb` & standalone `.tar.gz`, env-var tokens, `pdftotext` / built-in PDF extraction, no Apple Calendar).

---

## Quick Start

### 1. Download a Prebuilt Release (Recommended)

Grab the latest build from **[GitHub Releases](../../releases)** — no source checkout, Rust, or Node.js required:

- **macOS Apple Silicon (`arm64`)**: download `Zeno-*-mac-arm64.dmg` and drag `Zeno.app` to `/Applications`. Because releases are ad-hoc signed (no Apple Developer certificate), clear quarantine once before opening:
  ```bash
  xattr -cr /Applications/Zeno.app
  ```
- **Windows (`x64`)**: download `Zeno-*-win-x64.exe` (unsigned NSIS installer — if SmartScreen warns on first run, click **More info → Run anyway**) or `zeno-*-win32-x64.zip` (CLI + Web console).
- **Linux (`x64`)**: download `Zeno-*-linux-*.AppImage` / `.deb` (experimental desktop app) or `zeno-*-linux-x64.tar.gz` (CLI + Web console).
- **Standalone CLI + Web archive** (`darwin-arm64` / `linux-x64` / `win32-x64`):
  ```bash
  # macOS / Linux
  tar -xzf zeno-*.tar.gz && cd zeno-*
  ./bin/zeno-server --demo    # try Demo Mode at http://127.0.0.1:3721

  # Windows (PowerShell, after extracting zeno-*-win32-x64.zip)
  .\bin\zeno-server.exe --demo
  ```

On first launch, confirm your [separate data folder](docs/configuration.md) (default `~/ZenoData`), then pick a detected local AI CLI (such as Claude Code or `agy`) or configure **Fast Brain** inline (presets for DeepSeek, OpenRouter, OpenAI, Anthropic, Gemini, and local Ollama — API keys go straight to the system credential store; see [docs/ai-engines.md](docs/ai-engines.md)). No workspace setup is needed: everything starts in one default space. Zeno then opens **Ask Zeno** so you can connect sources, add WeChat routing rules, and create isolated workspaces through conversation (rendering inline credential / OAuth / QR setup cards so raw secrets never enter chat context), or configure everything manually anytime in **Settings → Sources** (sources and isolated workspaces) and **Settings → AI engine**. `lark-cli` / `wecom-cli` are only needed if you enable Feishu or WeCom.

### 2. Build from Source

**Requirements:** macOS, Windows, or Linux, **Rust ≥ 1.89**, **Node.js ≥ 22.19**, **pnpm** (`corepack enable`).

<details>
<summary><strong>Demo Mode &amp; CLI / Web Console from Source</strong></summary>

```bash
git clone <repo-url> zeno && cd zeno
./scripts/bootstrap.sh                          # builds backend + console (--skip-web, --demo)
backend/target/release/zeno-server --demo       # http://127.0.0.1:3721 (--reset, --locale en|zh-CN)
```

On Windows (PowerShell; `scripts/bootstrap.sh` is macOS / Linux only), build the backend and console directly:

```powershell
git clone <repo-url> zeno; cd zeno
cd backend; cargo build --locked --release; cd ..
cd web; pnpm install --frozen-lockfile; pnpm build; cd ..
cd pi-worker; pnpm install --frozen-lockfile; pnpm build; cd ..
.\backend\target\release\zeno-server.exe --demo   # http://127.0.0.1:3721
```

Demo Mode runs on a throwaway data root (`$TMPDIR/zeno-demo`) with sample workspaces and todos — all collectors are off and AI auto-triage is paused.

To run against your own data folder (`~/ZenoData`, overridable via `ZENO_ROOT` / `--root`):

```bash
backend/target/release/zeno-runtime init-root --root ~/ZenoData
ZENO_ROOT=~/ZenoData backend/target/release/zeno-server   # open http://127.0.0.1:3721

export ZENO_ROOT=~/ZenoData PATH="$PWD/backend/target/release:$PATH"
zeno-sync     # incremental collection (--only <workspace|connection id|wechat|feishu>)
zeno-status   # status panel
```

On Windows (PowerShell):

```powershell
.\backend\target\release\zeno-runtime.exe init-root --root "$HOME\ZenoData"
$env:ZENO_ROOT = "$HOME\ZenoData"
.\backend\target\release\zeno-server.exe   # open http://127.0.0.1:3721
```

Optionally install `launchd` agents ([docs/background-services.md](docs/background-services.md)), or build and install `Zeno.app` locally (see [desktop/README.md](desktop/README.md)).

</details>

---

## Architecture

```mermaid
flowchart LR
    subgraph Sources["External Signals (Read-Only)"]
        S1["Feishu · WeCom · DingTalk · WeChat Queue"]
        S2["GitHub · GitLab · CNB · Local Git"]
        S3["IMAP · Exchange EWS Mail"]
    end

    subgraph Local["Your Machine (Local-First)"]
        C["zeno-sync & Event Router<br/>(Local Prescreen)"]
        D[("Isolated Data Root<br/>~/ZenoData<br/>inbox/ · todos/ · memory/")]
        V[("Local Obsidian Vaults<br/>(shared or per-workspace · optional)")]
        M["Local MCP Server<br/>(zeno-mcp · workspace guard)"]
        UI["React Console (:3721)<br/>Todo Workbench · Ask Zeno · Desktop App"]
    end

    subgraph AI["Your Chosen AI & Runners"]
        E["Claude Code · Antigravity<br/>Codex · OpenCode · Fast Brain"]
        R["Mode-less Session Runners & Sub-Agents<br/>(built-in CLI · fast · zeno-runner-v1)"]
    end

    S1 & S2 & S3 --> C
    C --> D
    D <--> V
    D <--> M
    V <--> M
    M <--> E
    D <--> UI
    UI -. "Explicit Human Approval" .-> E & R
```

**Local MCP (`zeno`, tools `zeno_*`):** **stdio** via `backend/target/release/zeno-mcp --root /path/to/data` · **Streamable HTTP** via `POST http://127.0.0.1:3721/mcp` while the console is running.

---

## Screenshots

<table>
  <tr>
    <td width="50%" valign="top">
      <img src="docs/assets/console-ask-en.png" alt="Ask Zeno Workspace" width="100%" />
      <p align="center"><strong>Ask Zeno</strong> — Parallel cross-workspace threads, compact interleaved execution trace, FIFO turn queue &amp; live steering, inline file preview, sandboxed sub-agents, and one-click Obsidian export.</p>
    </td>
    <td width="50%" valign="top">
      <img src="docs/assets/console-settings-en.png" alt="Settings" width="100%" />
      <p align="center"><strong>Settings</strong> — General preferences (themes, quiet hours, proxy, shortcuts, export), source connections and WeChat routing rules, isolated workspaces, and Obsidian vaults.</p>
    </td>
  </tr>
</table>

---

## License

[Apache License 2.0](LICENSE), copyright Zeno contributors (see [NOTICE](NOTICE)).
