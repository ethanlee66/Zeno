<div align="center">

<img src="docs/assets/zeno-logo.png" width="96" height="96" alt="Zeno logo" />

# Zeno

**A local-first personal agent — don't just track todos, get the work done right inside them.**

Pull chat, mail, and Git signals onto your machine — one zero-config space by default, more workspaces when you want to keep track of what belongs where — distill noise into todos with local rules, and work right inside any todo to inspect context, edit code in on-demand Git worktrees, run tests, preview files, and draft replies in your own tone — keeping every external action behind your explicit approval, from your desktop or a paired Android phone over your private network.

<p>
  <a href="LICENSE"><img src="https://img.shields.io/badge/License-Apache_2.0-blue.svg?style=flat-square" alt="Apache 2.0 License" /></a>
  <img src="https://img.shields.io/badge/Rust-%E2%89%A5_1.89-orange.svg?style=flat-square&logo=rust" alt="Rust >= 1.89" />
  <img src="https://img.shields.io/badge/Node.js-%E2%89%A5_22.19-339933.svg?style=flat-square&logo=node.js&logoColor=white" alt="Node.js >= 22.19" />
  <img src="https://img.shields.io/badge/Platform-macOS_%7C_Windows_%7C_Linux_%7C_Android-lightgrey.svg?style=flat-square" alt="Platform: macOS, Windows, Linux, Android" />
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

In most todo apps, capturing a task is where the tool stops — you still jump back into chat threads for context, switch to a terminal or IDE to do the actual work, and write a reply by hand. In Zeno, **every todo is a live agent workbench**:

1. **Agent-state queue, full context &amp; visual attachments** — Todos group by what needs you now (**Your turn**, **Zeno is working**, **To-dos**) with live running and completion animations. The surrounding conversation window and source attachments (Feishu, WeCom, WeChat, Mail) stay linked to the todo as image thumbnails and typed file cards, with inline preview for images, PDFs, Office docs, spreadsheets, Markdown, and code.
2. **Mode-less investigation &amp; coding** — Type directly in the todo's composer (with the unified model picker and engraved aperture-lens dial for reasoning effort): agents read your registered repos (or any local folder you pick) with zero initial Git overhead, and when code changes are needed, check out an isolated Git worktree branch on demand (`zeno_prepare_worktree`) in the same turn to edit files and run tests — without touching your main checkout or breaking native `--resume`.
3. **Compact execution trace, live steering &amp; suggested next line** — Reasoning, file reads/edits, commands, and worktree actions interleave chronologically in a flat single-line trace expandable inline; press `Enter` while running to queue follow-ups, or `⌘/Ctrl+Enter` to interrupt and steer immediately. When an agent stops, Zeno suggests your most likely next reply (click to send or edit first), and remembers recurring steering habits for that workspace.
4. **Results panel, replies in your tone &amp; release lock** — Finished turns gather deliverables and a reply draft matched to the tone of messages you sent in that chat/workspace inside a collapsible top-right **Results** panel. Review or tweak (`E`) and press `⌘⇧C` (`Ctrl+Shift+C` on Windows/Linux) to copy the reply and mark the todo done in one keystroke; `git push` stays locked unless your message explicitly names merge, push, or release.

---

## Why Zeno

<table>
  <tr>
    <td width="50%" valign="top">
      <h3>🗂️ Local-First &amp; Lightweight Workspaces</h3>
      <p>Plain files on your machine (<code>todos/*.md</code>, <code>inbox/</code>, <code>memory/</code>). Start with one zero-config default space; add <strong>workspaces</strong> when you want them, so every todo, message, repo, and memory shows what it belongs to. Agents look in the owning workspace first and can use the others when the task needs it. Fold a workspace back into the default space anytime (merge wizard or <code>zeno-domains merge</code>).</p>
    </td>
    <td width="50%" valign="top">
      <h3>✅ Human-in-the-Loop, Sandbox &amp; Release Lock</h3>
      <p>Collectors are read-only and tokens stay in macOS Keychain, Windows Credential Manager, or env vars. Agent turns run inside workspace-scoped sandboxes by default while outbound messages, pushes/PRs, and edits to existing notes wait for your explicit approval. "OK" / "continue" covers code and tests only — <code>git push</code> stays locked unless you explicitly name merge, push, or release (<a href="SECURITY.md">Security Model</a>).</p>
    </td>
  </tr>
  <tr>
    <td width="50%" valign="top">
      <h3>🛠️ Inline Todo Workbench &amp; Mode-less Coding</h3>
      <p>Work through any todo inline with agent-state grouping (<strong>Your turn</strong> / <strong>Zeno is working</strong> / <strong>To-dos</strong>), live run animations, image thumbnails &amp; typed file cards, a collapsible top-right <strong>Results</strong> panel, reply drafts matched to your own tone (plus per-workspace reply requirements), and suggested next replies. Agents read workspace repos or any picked local folder directly and check out an isolated Git worktree on demand (<code>zeno_prepare_worktree</code>) without breaking <code>--resume</code>.</p>
    </td>
    <td width="50%" valign="top">
      <h3>💬 Ask Zeno Hands Out Work &amp; Reports Back</h3>
      <p>Run uncapped <a href="docs/ask-zeno.md">Ask Zeno</a> threads in parallel with a unified compact execution trace (interleaved reasoning &amp; tool rows with live duration), persistent FIFO turn queuing (<code>Enter</code> to queue, <code>⌘/Ctrl+Enter</code> to interrupt &amp; steer), and conversational setup. Name the work and Zeno starts it in the to-do's own session or a <strong>child thread</strong>, several at a time, then reports back; plans run only after you click approve. Fast Brain chat runs on the bundled Pi worker.</p>
      <p>Or talk instead of typing: <a href="docs/configuration.md#dictation">dictation</a> runs on your Mac (macOS 26 or later) and also works from the phone.</p>
    </td>
  </tr>
  <tr>
    <td width="50%" valign="top">
      <h3>🔌 Bring Your Own AI, Model Picker &amp; Runner Plugins</h3>
      <p>Triage, chat, and run tasks via <strong>Claude Code (<code>claude</code>), Antigravity (<code>agy</code>), Codex CLI (<code>codex</code>), OpenCode (<code>opencode</code>), Fast Brain (<code>fast</code>)</strong>, <strong><a href="docs/coding-runners.md#t3-code">T3 Code</a></strong> through its runner plugin, or drop-to-install <a href="docs/coding-runners.md"><code>zeno-runner-v1</code> plugin zip packages</a> (SHA-256 verified, with in-place upgrade and rollback). Features a unified model picker with live model &amp; effort discovery (Claude Code, Codex, Antigravity), an engraved aperture-lens dial for reasoning effort, per-runner default models, and mid-thread switching.</p>
    </td>
    <td width="50%" valign="top">
      <h3>⚡ Minute-Level Triage, Sources &amp; WeChat Plugins</h3>
      <p>Every source is a connection in <strong>Settings → Sources</strong> — multiple GitHub / GitLab / CNB / DingTalk / Slack connections per workspace, Feishu, WeCom WebSocket, Mail, and WeChat (drop queue or drop-to-install <a href="docs/design/collector-plugins.md"><code>zeno-collector-v1</code> collector plugins</a> with Zeno-side privacy &amp; routing enforcement). Private chats and <code>@mentions</code> reach AI within 2–5 minutes while local rules prescreen noise; a searchable WeChat chat picker and <strong>AI auto-classify</strong> organize workspace routing rules with preview before saving.</p>
    </td>
  </tr>
  <tr>
    <td width="50%" valign="top">
      <h3>📓 Personal Memory, Learned Habits &amp; Obsidian Vaults</h3>
      <p>Meaning-grouped memory (decisions, agreements, promises, facts) plus <a href="docs/design/owner-habits.md">self-correcting owner habits</a> learned from how you steer to-do sessions — backed by your own quotes with one-click undo. Workspaces can share one local Obsidian vault or use their own (<code>config/notes.json</code>), with incremental full-text search, MCP note tools, one-click export, approval-gated edits, and an optional read-only memory mirror.</p>
    </td>
    <td width="50%" valign="top">
      <h3>📱 Opt-In Remote Access &amp; Android Companion App</h3>
      <p>Default-off loopback listener (<code>127.0.0.1:3723</code>) reached over a private network such as Tailscale Serve — no cloud account and no relay. Pair in <strong>Settings → Remote access</strong> via a 10-minute one-time QR code with scoped tokens (<code>read</code> / <code>operate</code> / <code>approve</code>), content-hash-pinned approvals, instant revocation, and audit logs. The native Android client (<code>mobile/</code>, prebuilt APK in Releases or self-built) adds biometric lock, background SSE notifications, Ask Zeno with attachments, child threads, live session steering &amp; plan approval, to-dos, foldable dual-pane layout, and synced console accent colors (<a href="docs/design/remote-access.md">Design</a>).</p>
    </td>
  </tr>
  <tr>
    <td width="50%" valign="top">
      <h3>📊 Usage Breakdown &amp; Logs / Diagnostics</h3>
      <p>Interactive <strong>Usage</strong> page breaking down token spend by purpose, workspace, model, and provider (click any bar or row to cross-filter), alongside <strong>Settings → Status → Logs &amp; Diagnostics</strong> with writer-set log levels, search, a 7-day errors/warnings view, and secret-masked Markdown diagnostics bundles.</p>
    </td>
    <td width="50%" valign="top">
      <h3>🏷️ Tags, Themes, Search &amp; Quiet Hours</h3>
      <p><code>#tag</code> labels on todos, click one to filter Today, light / dark / system themes synced to the desktop window chrome, a theme color that follows your Zeno logo, adjustable list density, a collapsible icon rail with customizable workspace icons, Spotlight-style global search (<code>⌘K</code> / <code>Ctrl+K</code>), do-not-disturb schedules, proxy &amp; timezone controls, and credential-free Markdown / JSON backups.</p>
    </td>
  </tr>
</table>

> **Platform:** **macOS** (`arm64` Apple Silicon & `x64` Intel Electron tray desktop app, Keychain, Apple Calendar, PDFKit), **Windows** (`x64` NSIS installer & standalone `.zip`, Windows Credential Manager, built-in PDF text extraction, no Apple Calendar), **Linux** (`x64` experimental `AppImage` / `.deb` & standalone `.tar.gz`, env-var tokens, `pdftotext` / built-in PDF extraction, no Apple Calendar), and **Android 13+** (`arm64-v8a` companion APK in GitHub Releases or self-built from `mobile/`, connecting over a private network such as Tailscale Serve).

---

## Quick Start

### 1. Download a Prebuilt Release (Recommended)

Grab the latest build from **[GitHub Releases](../../releases)** — no source checkout, Rust, or Node.js required:

- **macOS (`arm64` Apple Silicon / `x64` Intel)**: download `Zeno-*-mac-arm64.dmg` (Apple Silicon) or `Zeno-*-mac-x64.dmg` (Intel) and drag `Zeno.app` to `/Applications`. Because releases are ad-hoc signed (no Apple Developer certificate), clear quarantine once before opening:
  ```bash
  xattr -cr /Applications/Zeno.app
  ```
- **Windows (`x64`)**: download `Zeno-*-win-x64.exe` (unsigned NSIS installer — if SmartScreen warns on first run, click **More info → Run anyway**) or `zeno-*-win32-x64.zip` (CLI + Web console).
- **Linux (`x64`)**: download `Zeno-*-linux-*.AppImage` / `.deb` (experimental desktop app) or `zeno-*-linux-x64.tar.gz` (CLI + Web console).
- **Android 13+ (`arm64-v8a`)**: download `Zeno-*-android-arm64.apk` (companion app signed with Zeno's independent open-source release key; pair with **Settings → Remote access** over Tailscale Serve). Or build & sign with your own local key below.
- **Standalone CLI + Web archive** (`darwin-arm64` / `darwin-x64` / `linux-x64` / `win32-x64`):
  ```bash
  # macOS / Linux
  tar -xzf zeno-*.tar.gz && cd zeno-*
  ./bin/zeno-server --demo    # try Demo Mode at http://127.0.0.1:3721

  # Windows (PowerShell, after extracting zeno-*-win32-x64.zip)
  .\bin\zeno-server.exe --demo
  ```

On first launch, confirm your [separate data folder](docs/configuration.md) (default `~/ZenoData`), then pick Claude Code, Codex or Antigravity: Zeno finds an installed CLI, or downloads it with the vendor's own installer and opens the browser to sign in, so you never need a terminal. Or configure **Fast Brain** inline (presets for DeepSeek, OpenRouter, OpenAI, Anthropic, Gemini, and local Ollama — API keys go straight to the system credential store; see [docs/ai-engines.md](docs/ai-engines.md)). No workspace setup is needed: everything starts in one default space. Zeno then opens **Ask Zeno** so you can connect sources, add WeChat routing rules, and create workspaces through conversation (rendering inline credential / OAuth / QR setup cards so raw secrets never enter chat context), or configure everything manually anytime in **Settings → Sources** (sources and workspaces) and **Settings → AI engine**. `lark-cli` / `wecom-cli` are only needed if you enable Feishu or WeCom.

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
zeno-sync     # incremental collection (--only <workspace|connection id|wechat|feishu|slack>)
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

<details>
<summary><strong>Android Companion App (Build &amp; Sign Locally)</strong></summary>

Prefer signing with your own local key instead of installing the GitHub Release APK? Requirements: **JDK 17**, **Android SDK** (`ANDROID_HOME`), **Node.js ≥ 22.19**, and **pnpm**.

```bash
./mobile/scripts/build-apk.sh      # produces mobile/dist/zeno.apk signed with your local key
```

Then enable **Settings → Remote access** in the Zeno console, expose `127.0.0.1:3723` over Tailscale Serve (`tailscale serve --bg http://127.0.0.1:3723`), install `mobile/dist/zeno.apk` on your phone, and scan the one-time pairing QR code. See [docs/design/remote-access.md](docs/design/remote-access.md) and [SECURITY.md](SECURITY.md) for the security model and permission scopes.

</details>

---

## Architecture

```mermaid
flowchart LR
    subgraph Sources["External Signals (Read-Only)"]
        S1["Feishu · WeCom · DingTalk · Slack · WeChat Queue / Plugins"]
        S2["GitHub · GitLab · CNB · Local Git"]
        S3["IMAP · Exchange EWS Mail"]
    end

    subgraph Local["Your Machine (Local-First)"]
        C["zeno-sync & Event Router<br/>(Local Prescreen · 2–5 min Triage)"]
        D[("Separate Data Root<br/>~/ZenoData<br/>inbox/ · todos/ · memory/")]
        V[("Local Obsidian Vaults<br/>(shared or per-workspace · optional)")]
        M["Local MCP Server<br/>(zeno-mcp · workspace guard)"]
        UI["React Console (:3721)<br/>Todo Workbench · Ask Zeno · Desktop App"]
        RL["Remote Listener (:3723 · opt-in)<br/>Scoped Tokens · Allowlist · Audit Log"]
    end

    subgraph AI["Your Chosen AI & Runners"]
        E["Claude Code · Antigravity<br/>Codex · OpenCode · Fast Brain"]
        R["Mode-less Session Runners & Child Threads<br/>(built-in CLI · fast · zeno-runner-v1)"]
    end

    P["Android Companion (mobile/)<br/>Tailscale Serve HTTPS · Biometric Lock"]

    S1 & S2 & S3 --> C
    C --> D
    D <--> V
    D <--> M
    V <--> M
    M <--> E
    D <--> UI
    P <-->|"Private Network (Tailscale)"| RL
    RL <--> D
    UI -. "Explicit Human Approval" .-> E & R
    RL -. "Hash-Pinned Approval" .-> E & R
```

**Local MCP (`zeno`, tools `zeno_*`):** **stdio** via `backend/target/release/zeno-mcp --root /path/to/data` · **Streamable HTTP** via `POST http://127.0.0.1:3721/mcp` while the console is running.

---

## Screenshots

<table>
  <tr>
    <td width="50%" valign="top">
      <img src="docs/assets/console-ask-en.png" alt="Ask Zeno Workspace" width="100%" />
      <p align="center"><strong>Ask Zeno</strong> — Parallel cross-workspace threads, compact interleaved execution trace, FIFO turn queue &amp; live steering, inline file preview, child threads for dispatched work, and one-click Obsidian export.</p>
    </td>
    <td width="50%" valign="top">
      <img src="docs/assets/console-settings-en.png" alt="Settings" width="100%" />
      <p align="center"><strong>Settings</strong> — General preferences (themes, quiet hours, proxy, shortcuts, export), source connections, WeChat chat picker &amp; AI auto-classify, workspaces, remote access, and Obsidian vaults.</p>
    </td>
  </tr>
</table>

---

## License

[Apache License 2.0](LICENSE), copyright Zeno contributors (see [NOTICE](NOTICE)).
