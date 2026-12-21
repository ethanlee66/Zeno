# Background services (macOS)

[简体中文](zh-CN/background-services.md)

The console can be run by hand (`zeno-server`), but event-driven triage, reminders and the nightly jobs need a supervisor. Choose **one** of the two options below — **never run both**: each starts its own services and they fight over port 3721.

## Option A: desktop app (recommended)

`Zeno.app` lives in the tray, opens with `⌘⇧J`, can launch at login, and supervises:

- the web console (`zeno-server`, kept alive with backoff),
- the Feishu event stream and the optional Feishu bot,
- the zero-token prescreen (every `triage_prescreen.interval_minutes`, default 30),
- Watch on `inbox/wechat/queue/`,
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
- Job PATH = `extra_path` from `config/runtime.json` + Homebrew / system directories. `http_proxy` from `runtime.json` is injected into collector child processes only while it is reachable.
- launchd installs only the five jobs above; reminders, housekeeping and memory consolidation are supervised by the desktop app.
- Fast Brain chat in Ask Zeno runs a Node worker from the checkout: build it once with `pnpm --dir pi-worker install --frozen-lockfile && pnpm --dir pi-worker build` (rebuild after updates), and make Node ≥ 22.19 reachable on the job PATH (or set `ZENO_PI_NODE` to a node binary).

## Common notes

- The data directory is the repository by default; point `ZENO_ROOT` elsewhere to separate code and data.
- Logs go to `state/launchd-*.log` in both setups (historical file names).
- To restart services, use the tray menu or the console's **Settings → Status**.
- Preview the router without calling any AI: `backend/target/release/zeno-event-router --mode prescreen --dry-run`.
