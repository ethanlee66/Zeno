<div align="center">

<img src="docs/assets/zeno-logo.png" width="96" height="96" alt="Zeno logo" />

# Zeno

**A local-first personal agent.**

Pull work and life signals onto your own machine, isolate them by domain, triage them with your local AI engine over MCP, and keep every external action behind explicit human approval.

<p>
  <a href="LICENSE"><img src="https://img.shields.io/badge/License-Apache_2.0-blue.svg?style=flat-square" alt="Apache 2.0 License" /></a>
  <img src="https://img.shields.io/badge/Rust-%E2%89%A5_1.89-orange.svg?style=flat-square&logo=rust" alt="Rust >= 1.89" />
  <img src="https://img.shields.io/badge/Node.js-%E2%89%A5_20-339933.svg?style=flat-square&logo=node.js&logoColor=white" alt="Node.js >= 20" />
  <img src="https://img.shields.io/badge/Platform-macOS_%7C_Windows_%7C_Linux-lightgrey.svg?style=flat-square" alt="Platform: macOS, Windows, Linux" />
  <img src="https://img.shields.io/badge/MCP-stdio_%26_HTTP-6E56CF.svg?style=flat-square" alt="MCP Ready" />
</p>

<p>
  <strong>English</strong> · <a href="README.zh-CN.md">简体中文</a>
</p>

<p>
  <a href="#why-zeno">Why Zeno</a> ·
  <a href="#quick-start">Quick Start</a> ·
  <a href="#architecture">Architecture</a> ·
  <a href="#screenshots">Screenshots</a>
</p>

</div>

<br />

<div align="center">
  <img src="docs/assets/console-today-en.png" alt="Zeno Console — Today Focus view" width="100%" />
  <p><em>Today Focus cockpit — collapsible sidebar with customizable domain icons, Spotlight-style global search (⌘K / Ctrl+K), prioritized cross-domain todos, due reminders, and suggested next steps.</em></p>
</div>

---

## Why Zeno

<table>
  <tr>
    <td width="50%" valign="top">
      <h3>🗂️ Local-First &amp; Strictly Isolated</h3>
      <p>Plain files on your machine (<code>todos/*.md</code>, <code>inbox/</code>, <code>memory/</code>). Each domain has its own inbox, todos, and collectors; local MCP enforces a single explicit domain and refuses cross-domain calls.</p>
    </td>
    <td width="50%" valign="top">
      <h3>✅ Human-in-the-Loop by Default</h3>
      <p>Collectors are read-only and tokens stay in macOS Keychain, Windows Credential Manager, or env vars. Outbound messages, pushes/PRs, edits to existing notes, and unapproved agent actions wait for your explicit approval (<a href="SECURITY.md">Security Model</a>).</p>
    </td>
  </tr>
  <tr>
    <td width="50%" valign="top">
      <h3>⚡ Zero-Token Prescreen</h3>
      <p>Local rules, file watch, and event streams wake your AI only when new signals arrive — turning noise into plain Markdown todos.</p>
    </td>
    <td width="50%" valign="top">
      <h3>🔌 Bring Your Own AI &amp; Runners</h3>
      <p>Triage and chat via <strong>Claude Code, Antigravity (<code>agy</code>), Codex CLI, OpenCode, or Fast Brain</strong>. Run code and non-code task sessions on built-in CLI runners or <a href="docs/coding-runners.md"><code>zeno-runner-v1</code> external plugins</a>, each with its own default models.</p>
    </td>
  </tr>
  <tr>
    <td width="50%" valign="top">
      <h3>💬 Parallel Ask Zeno &amp; Sub-Agents</h3>
      <p>Keep multiple <a href="docs/ask-zeno.md">Ask Zeno</a> threads running in parallel with full history and anytime handoff to task sessions. When work splits cleanly, Ask Zeno spawns sandboxed sub-agents and automatically checks deliveries against your acceptance list.</p>
    </td>
    <td width="50%" valign="top">
      <h3>📓 Per-Domain Obsidian Vaults</h3>
      <p>Bind each domain to its own local Obsidian vault (<code>config/notes.json</code>) for incremental full-text search, MCP note tools, one-click export of replies and task deliverables, approval-gated edits to existing notes, and an optional read-only memory mirror.</p>
    </td>
  </tr>
  <tr>
    <td width="50%" valign="top">
      <h3>🎨 Themes, Search &amp; Ergonomic Console</h3>
      <p>Light, dark, and system themes with 4 brand accent palettes, adjustable list density, a collapsible icon rail with customizable low-saturation domain icons, Spotlight-style global search (<code>⌘K</code> / <code>Ctrl+K</code>), and accidental-hit-safe shortcuts.</p>
    </td>
    <td width="50%" valign="top">
      <h3>🔔 Quiet Hours, Runtime &amp; Export</h3>
      <p>Configure do-not-disturb schedules, reminder priority thresholds, close-to-tray behavior, custom desktop wake shortcuts, HTTP proxy &amp; timezones, and one-click Markdown / JSON backups (never including credentials).</p>
    </td>
  </tr>
</table>

> **Platform:** **macOS** (`arm64` Electron tray desktop app, Keychain, Apple Calendar, PDFKit), **Windows** (`x64` NSIS installer & standalone `.zip`, Windows Credential Manager, built-in PDF text extraction, no Apple Calendar), and **Linux** (`x64` experimental `AppImage` / `.deb` & standalone `.tar.gz`, env-var tokens, `pdftotext` / built-in PDF extraction, no Apple Calendar).

---

## Quick Start

### 1. Download a Prebuilt Release (Recommended)

Grab the latest build from **GitHub Releases** — no source checkout, Rust, or Node.js required:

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

On first launch, pick or confirm your [separate data folder](docs/configuration.md) (default `~/ZenoData`), then set up your domains in **Settings → Domains & sources** and pick an AI engine (local CLI such as Claude Code / `agy` / Codex / OpenCode, or an API key via Fast Brain; see [docs/ai-engines.md](docs/ai-engines.md)) in **Settings → AI engine**. `lark-cli` is only needed if you enable Feishu.

### 2. Build from Source

**Requirements:** macOS, Windows, or Linux, **Rust ≥ 1.89**, **Node.js ≥ 20**, **pnpm** (`corepack enable`).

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
.\backend\target\release\zeno-server.exe --demo   # http://127.0.0.1:3721
```

Demo Mode runs on a throwaway data root (`$TMPDIR/zeno-demo`) with sample domains and todos — all collectors are off and AI auto-triage is paused.

To run against your own data folder (`~/ZenoData`, overridable via `ZENO_ROOT` / `--root`):

```bash
backend/target/release/zeno-runtime init-root --root ~/ZenoData
ZENO_ROOT=~/ZenoData backend/target/release/zeno-server   # open http://127.0.0.1:3721

export ZENO_ROOT=~/ZenoData PATH="$PWD/backend/target/release:$PATH"
zeno-sync     # incremental collection (--only <domain|wechat|feishu>)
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
        C["zeno-sync & Event Router<br/>(0-Token Prescreen)"]
        D[("Isolated Data Root<br/>~/ZenoData<br/>inbox/ · todos/ · memory/")]
        V[("Local Obsidian Vaults<br/>(per-domain · optional)")]
        M["Local MCP Server<br/>(zeno-mcp · single-domain guard)"]
        UI["React Console (:3721)<br/>& Desktop App"]
    end

    subgraph AI["Your Chosen AI & Runners"]
        E["Claude Code · Antigravity<br/>Codex · OpenCode · Fast Brain"]
        R["Task-Session Runners & Sub-Agents<br/>(built-in CLI · zeno-runner-v1)"]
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
      <img src="docs/assets/console-ask-en.png" alt="Ask Zeno Drawer" width="100%" />
      <p align="center"><strong>Ask Zeno</strong> — Parallel cross-domain threads, sandboxed sub-agents, one-click Obsidian export, and per-action permission cards.</p>
    </td>
    <td width="50%" valign="top">
      <img src="docs/assets/console-settings-en.png" alt="Domains and Sources Settings" width="100%" />
      <p align="center"><strong>Settings &amp; Domains</strong> — General preferences (themes, quiet hours, proxy, shortcuts, export), domain collectors, isolation rules, and per-domain Obsidian vaults.</p>
    </td>
  </tr>
</table>

---

## License

[Apache License 2.0](LICENSE), copyright Zeno contributors (see [NOTICE](NOTICE)).
