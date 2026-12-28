# Zeno desktop app (Electron)

Wraps the Zeno console in a tray app and **replaces launchd** as the supervisor of all background services. Code and data stay in the repository directory; the desktop app only provides the window, tray and process supervision.

## What it supervises

| Job | What it does | Trigger |
|---|---|---|
| Web console | native Rust HTTP server `zeno-server`, default `127.0.0.1:3721` | always on, restarted with exponential backoff |
| Feishu event stream | `zeno-event-router` subscribed to Feishu WebSocket events (and the optional Feishu bot) | always on when configured |
| New message triage | `zeno-event-router --mode tick`: syncs the sources that are due and wakes the AI engine from `config/brain.json` only when messages need it ([timing](../docs/background-services.md#new-message-triage)) | every 30 seconds, and 5 seconds after a WeChat file or `inbox/wechat/queue/` changes (at least 15 seconds apart); off with `triage_prescreen.enabled: false` in `config/events.json` |
| Catch-up | summarizes the day's deltas, wakes the AI engine if needed | weekdays 12:30 and 18:30 |
| Reminders | `due:` reminders | every N minutes (`schedules.reminders` in `config/events.json`, default 2, at most 10) |
| Housekeeping | deterministic, no model call: archives completed todos older than 3 days, proposes recurring-rule hints, weekly memory checkup (when `checkup.weekly` is on), search index sync | daily 23:00 (fixed) |
| Memory dreaming | nightly memory consolidation | `dreaming.time` in `config/memory.json` (default 23:30); off when `dreaming.mode` is `"off"` |

Child processes receive `ZENO_SUPERVISOR_URL` / `ZENO_SUPERVISOR_TOKEN` and talk to the desktop app through a local bridge: the console's "restart Feishu events" action, background job status and reminder notifications go through it. When the desktop app isn't running, the backend falls back to launchctl / macOS notifications. Logs go to `state/launchd-*.log` in the data directory (historical file names).

## Window and tray

- Global shortcut: `⌘⇧J` (Windows / Linux: `Ctrl+Shift+J`); `⌘,` opens Settings.
- Tray icon: the number next to it (macOS; a tooltip elsewhere) is how much waits for you: things to approve or answer, and finished work you have not taken over. "!" means something needs repair, such as an expired login.
- macOS: a click on the icon opens a small panel (`/tray.html` from the local service) with the same groups; a right click or Ctrl-click opens the menu. While the service does not answer, every click opens the menu.
- Tray menu: what needs repair, what waits for you, what Zeno works on and what is due today; a click opens it in the console. Below: open the console, new to-do, and **More** with sync and triage now, logs folder, data folder and updates. Empty groups are left out. It is read from the local service every 30 seconds (10 while something runs, 3 while the panel is open), also while the window is closed.
- Software updates: the updater (`updater.ts`) knows what is newer and what was skipped, `updatePrompt.ts` alone decides whether to come up by itself, and the window shows `/update.html` from the local service. If that page cannot load, the console opens instead.
- The console's **Settings → Status** also offers launch at login, hide to tray on close, test notification, and open log / working directories.
- After the window has been hidden for a while, the renderer is released to save memory (`releaseWindowOnHide`).

## Build and install

Requires Node.js, pnpm and Rust / Cargo (≥ 1.89). `dev`, `build`, `pack` and `dist` build all native backend binaries first.

```bash
cd desktop
pnpm install
pnpm dev                                   # development: compile and start Electron against this checkout
pnpm test                                  # unit tests
```

**Install to `/Applications/Zeno.app` on macOS** (builds `web/` first, then packages, signs and installs):

```bash
node scripts/install-macos.mjs                         # first install / upgrade
node scripts/install-macos.mjs --switch-from-launchd   # coming from launchd: unload the launchd jobs, then start the app
```

- A usable code-signing identity is needed (Apple Development / Developer ID certificate, or set `CSC_NAME`) so macOS notification and automation permissions survive upgrades.
- **Do not run launchd jobs and the desktop app at the same time**: each starts its own services and they fight over port 3721.
- Native builds are supported on macOS (`arm64`), Windows (`x64`, unsigned NSIS installer), and Linux (`x64`, experimental `AppImage` / `.deb`).

## Where it finds code and data

Code directory (must contain `backend/Cargo.toml`), first valid of:

1. environment variable `ZENO_CODE_DIR`
2. the current checkout in development mode (`pnpm dev`)
3. `codeDir` in the desktop config
4. `~/zeno` (and the pre-rename default directory; pre-rename environment variable names still work, see `docs/MIGRATING.md`)

Data directory (your config, todos, memory, `state/`), kept separate from the code directory: `ZENO_ROOT` → `dataRoot` in the desktop config (the pre-rename `jarvisRoot` key is still read) → the code directory itself if it already contains `config/domains.json` (single-directory setups) → otherwise `~/ZenoData` is used without asking if it already contains `config/domains.json`, else you are asked on first launch, defaulting to `~/ZenoData`. The choice is saved as `dataRoot`. The tray / menu bar "Data folder…" item shows the current folder and can switch to another one (services restart; existing data is not moved). A newly chosen folder is initialized with `zeno-runtime init-root`. Services run with the data directory as their working directory and receive `ZENO_ROOT`, `ZENO_CODE_DIR` and (when built) `ZENO_CALENDAR_BIN`. Proxy and extra PATH are read from `http_proxy` / `extra_path` in the data directory's `config/runtime.json`.

Backend binaries: `ZENO_BACKEND_DIR` → `backendDir` in the desktop config → `backend/target/release` under the code directory. Missing binaries produce an explicit "build first" message.

The app's own settings (window position, shortcut, port, launch at login …) are stored in Electron's userData directory as `desktop-config.json` (macOS: `~/Library/Application Support/Zeno/`; the install script migrates the pre-rename config directory automatically).

## Layout

```text
src/main/index.ts       app entry: window, tray, shortcuts, IPC
src/main/trayPanel.ts   panel under the macOS menu bar icon
src/main/supervisor.ts  process supervision and scheduling
src/main/bridge.ts      local bridge for Rust child processes (random token)
src/main/paths.ts       code / data directory resolution, runtime.json
src/main/config.ts      desktop-config.json read / write
src/preload/index.ts    window.zenoDesktop exposed to the console
scripts/                icon generation, backend build, macOS install script
```
