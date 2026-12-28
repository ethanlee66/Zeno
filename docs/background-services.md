# Background services (macOS)

[简体中文](zh-CN/background-services.md)

The console can be run by hand (`zeno-server`), but event-driven triage, reminders and the nightly jobs need a supervisor. Choose **one** of the two options below — **never run both**: each starts its own services and they fight over port 3721.

## Option A: desktop app (recommended)

`Zeno.app` lives in the tray, opens with `⌘⇧J`, can launch at login, and supervises:

- the web console (`zeno-server`, kept alive with backoff),
- the Feishu event stream and the optional Feishu bot,
- new message triage (a cheap check every 30 seconds and shortly after WeChat files change, see [below](#new-message-triage)),
- the catch-up check (weekdays 12:30 and 18:30),
- reminders from `due:` tokens (`schedules.reminders` in `config/events.json`, every 2 minutes by default),
- daily housekeeping at 23:00 (`zeno-event-router --mode housekeeping`, log `state/launchd-housekeeping.log`): deterministic, no AI call — archives completed todos older than 3 days, proposes recurring-rule hints, runs the weekly memory checkup (when `checkup.weekly` is on in `config/memory.json` and the last one is at least 7 days old) and syncs the search index. The time is fixed and it runs even when memory dreaming is off,
- nightly memory consolidation (`memory-dream`, at `dreaming.time` in `config/memory.json`, default 23:30; off when `dreaming.mode` is `"off"`).

```bash
cd desktop && pnpm install
node scripts/install-macos.mjs                          # build and install /Applications/Zeno.app
node scripts/install-macos.mjs --switch-from-launchd    # if launchd jobs were installed before
```

Details (code/data directory resolution, signing, settings): [desktop/README.md](../desktop/README.md).

## Option B: launchd

```bash
ZENO_LAUNCHD_PREFIX=com.yourname.zeno bash scripts/install_launchd.sh --dry-run   # generate and lint the plists only
bash scripts/install_launchd.sh      # install <prefix>.{web,watch,prescreen,catchup,feishu-events}
bash scripts/uninstall_launchd.sh
```

- The label prefix is `ZENO_LAUNCHD_PREFIX` > `launchd_prefix` in `config/runtime.json` > `com.zeno`.
- Job PATH = `extra_path` from `config/runtime.json` + Homebrew / system directories. `http_proxy` from `runtime.json` (or, when it is blank or unreachable, the OS system proxy on macOS / Windows) is injected into child processes only while it is reachable.
- `prescreen` runs `--mode tick` every minute and `watch` runs it when files appear in `inbox/wechat/queue/`. After updating from a version whose `watch` job used `--mode watch`, run `install_launchd.sh` again.
- launchd installs only the five jobs above; reminders, housekeeping and memory consolidation are supervised by the desktop app.
- Fast Brain chat in Ask Zeno runs a Node worker from the checkout: build it once with `pnpm --dir pi-worker install --frozen-lockfile && pnpm --dir pi-worker build` (rebuild after updates), and make Node ≥ 22.19 reachable on the job PATH (or set `ZENO_PI_NODE` to a node binary).

## New message triage

`zeno-event-router --mode tick` runs often and is cheap: it decides which sources to sync and whether the AI is needed. Most ticks call no AI.

How messages arrive:

| Source | When Zeno sees a new message |
| --- | --- |
| WeChat | when its files change, plus a safety check every 5 minutes; every 2 minutes through a collector plugin |
| WeCom | over its event stream |
| Feishu messages, Slack, mail | checked every 2 minutes (quiet Slack conversations every 10 to 30). Feishu sends message events only to bots, not for your own private chats |
| GitLab / CNB / GitHub, Feishu tasks and flags | catch-up check, Mon–Fri 12:30 and 18:30 |

When the AI runs:

- **Private chats and mentions of you**: after 2 minutes without a new message, at most 5 minutes after the first one.
- **Ordinary group chats and your own messages**: at most `triage_prescreen.interval_minutes` (default 30).
- Two runs of the same workspace are at least `coalesce_window_seconds` apart.
- A failed run is retried after 3, 10 and then 30 minutes; its messages are kept.
- Only inside `triage_prescreen.active_hours`. There is no daily limit on runs.

The Feishu and WeCom streams only receive events; they never start the AI themselves. These settings are in `config/events.json`; `triage_prescreen.enabled: false` turns new message triage off. To run it at once, use **More → Sync and triage now** in the tray menu.

## Common notes

- The data directory is the repository by default; point `ZENO_ROOT` elsewhere to separate code and data.
- Logs go to `state/launchd-*.log` in both setups (historical file names).
- To restart services, use the console's **Settings → Status**.
- Preview the router without calling any AI: `backend/target/release/zeno-event-router --mode prescreen --dry-run`.
