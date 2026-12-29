# Configuration

[简体中文](zh-CN/configuration.md)

Your configuration lives in the **data folder**, not in the code checkout; all paths below are relative to it. The repository only ships `*.example.*` templates (also embedded in the binaries). Everything below can be edited by hand or — for domains, sources, WeChat routing rules, the WeChat privacy policy and the AI engine — in the console's **Settings**.

## The data folder

Resolution order (backend, CLIs, MCP server and desktop app): `ZENO_ROOT` (or `--root`; the desktop app's `dataRoot` setting comes right after the environment) → a legacy checkout that already holds `config/domains.json` (single-directory installs keep working) → `~/ZenoData`.

Set it up once — the desktop app does this on first launch (asking for the folder, defaulting to `~/ZenoData`, and reusing an existing `~/ZenoData` that already holds `config/domains.json` or `CLAUDE.local.md` without asking); from the command line:

```bash
backend/target/release/zeno-runtime init-root --root ~/ZenoData [--locale en|zh-CN]
```

`init-root` is idempotent: it creates `config/ state/ inbox/wechat/queue/ todos/ memory/`, seeds starter files only when absent (`CLAUDE.local.md`, `todos/README.md`, memory starters) and writes the managed agent manuals. It does **not** create `config/domains.json`, and none is needed: without it Zeno runs as one built-in default space `personal`. The file is written only when you change that space or add a second workspace in **Settings → Sources** or by asking Zeno. Optional files can be started from the templates in the checkout:

```bash
cp config/sources.example.json  ~/ZenoData/config/sources.json    # all collectors ship enabled=false
cp config/events.example.json   ~/ZenoData/config/events.json     # optional; built-in defaults when missing
cp config/brain.example.json    ~/ZenoData/config/brain.json      # optional; AI engine (also Settings → AI engine)
cp config/repos.example.json    ~/ZenoData/config/repos.json      # optional; local repositories (also in the console)
cp inbox/wechat/buckets.example.json ~/ZenoData/inbox/wechat/buckets.json   # optional; else every chat goes to the default workspace
```

Services started by the desktop app or the backend get `ZENO_ROOT` and the backend binary directory on `PATH`, so agents call bare `zeno-sync` / `zeno-status` / `zeno-domains`. In your own shell, export `ZENO_ROOT` and add `backend/target/release` to `PATH` to do the same.

### Agent manuals: managed `CLAUDE.md`, your `CLAUDE.local.md`

- `CLAUDE.md` in the data folder is **managed by Zeno**: generated from [`templates/root/en/CLAUDE.md`](../templates/root/en/CLAUDE.md) or [`templates/root/zh-CN/CLAUDE.md`](../templates/root/zh-CN/CLAUDE.md) (by `locale`) and rewritten — previous copy backed up to `state/backups/` — whenever the template shipped in the binaries changes. `AGENTS.md` and `GEMINI.md` are managed pointers to it. To take ownership of one of these files, delete its first line (the `zeno:managed` marker); Zeno never touches it again. A file without the marker is left alone.
- `CLAUDE.local.md` is **yours**: identity, aliases, domain instances, paths and accounts. Zeno seeds it once from [`CLAUDE.local.example.md`](../CLAUDE.local.example.md) and never rewrites it.
- The repository's own `CLAUDE.md` is a guide for coding agents working on Zeno itself, not the runtime manual.

## Domains (`config/domains.json`)

A domain (the console says *workspace*) only says what something belongs to: every to-do, message, repository and memory is recorded under one. Ask Zeno and to-do sessions look there first and may read and work in the others; background triage and conversations started by an inbound webhook handle one domain at a time.

One object per domain; exactly one has `is_default: true` (messages that match no rule land there).

- `id` is the todo file stem (`todos/<id>.md`) and part of every todo's stable ID: **never rename it once in use**. Put old spellings and short names in `aliases`; every entry point (API, MCP, domain tags, WeChat routing rules) resolves aliases.
- `work: true` domains are triaged as work messages.
- `calendar: true` lets AI runs bound to that domain read the system calendar (`zeno_calendar_events`, macOS). When no domain sets it, only the default domain may.
- `inbox_dir` is the domain's snapshot directory (`inbox/<name>`, never `inbox/wechat`); `short_label` is used in the console; `brief_tag` (kept under its historical name) is the domain's tag in the agent domain map (`[<brief_tag> · P0-P3]`).
- `reply_style` (optional, up to 300 characters, line breaks allowed) is your requirement for reply drafts in this domain, e.g. "a bit more formal with managers". Leave it out and drafts follow the tone of messages you sent. In the console: **Reply requirement** in the workspace's settings dialog.

Check the result with `backend/target/release/zeno-domains` (add `--json` for machine output).

### Merging a workspace into the default space

Deleting a workspace (its tab in Settings → Sources & workspaces, `zeno_configure_domains`) is only for one nothing refers to any
more: while todos, routing rules, connections, recent messages, or any store the merge below would move (`repos.json`,
notes, memory, `events.json`, cards and other per-workspace state, …) still name it, the delete is refused with the list
and a pointer to merging instead.

A workspace you no longer need (say an old `family` domain) can be folded into the default space, or into any other one
with `--into`. The default space itself cannot be merged away; make another one the default first.

```bash
zeno-domains merge --from family                # dry run: what moves, notices
zeno-domains merge --from family --apply        # back up, then merge
```

Its todos join the same sections of the target's todo file with **unchanged ids** (open ones get `#<label>`; use
`--tag <label>` or `--no-tag`), its memory joins the target's (for the default space: the general
personal memory), connections, snapshots and sync cursors, WeChat routing rules,
`events.json` / `repos.json` / notes / personas / skills references and per-domain state (cards, drafts,
attachments, deliveries, chat sessions) move with it, and every old spelling (id, label, aliases, inbox folder name)
becomes an alias of the target so history keeps resolving. Work still running for the workspace (sync, chats, sessions,
queued items) makes it refuse; so do clashes it cannot resolve (a second Feishu / WeCom connection, two Obsidian vaults,
the same mail account or todo id on both sides). Every touched file is first copied to
`state/backups/domain-merge-<id>-<time>/`; if the merge is interrupted (or stops because something changed meanwhile), run the same command again to finish it, or give it up with `zeno-domains merge --from <id> --abandon` (nothing is rolled back; restore the backup's `files/` first if needed). A Feishu
connection takes its real-time events along. Quit Zeno (or stop its background services) before
merging from the command line; after a merge from the console, restart the background services. Details: `docs/design/phase4-merge-api.md`.

## Collectors (`config/sources.json`)

Every collector is a **connection** in the `connections` list, bound to a domain by `workspace`. Every template ships `enabled: false`; disabled connections are skipped and make no network calls.

```json
{
  "version": 2,
  "connections": [
    {"id": "work-github", "kind": "github", "label": "GitHub", "enabled": true, "workspace": "work", "primary": true, "config": {"repos": ["acme/core"]}},
    {"id": "work-github-2", "kind": "github", "label": "Open source", "enabled": true, "workspace": "work", "primary": false, "config": {"repos": ["acme/oss"]}}
  ],
  "wechat": {"enabled": false}
}
```

- `workspace` is a domain id or alias (omitted = the default domain; an unknown one is an error). Ids are lowercase letters, digits and `-` (≤ 48), starting and ending with a letter or digit, and may not equal `all`, `wechat`, `feishu`, `wecom`, `mail`, `slack` or any workspace id, alias or label (`zeno-sync --only` resolves those first); likewise a workspace spelling may not equal an existing connection id. `config` holds the collector settings (table below), without `enabled`.
- The **primary** connection of a `(workspace, kind)` syncs to `<inbox>/<kind>` with source key `<inbox_key>_<kind>` and default credentials `zeno-<domain>-<kind>-token|secret` / `ZENO_<DOMAIN>_<KIND>_TOKEN|SECRET`. Only `github`, `gitlab`, `cnb`, `dingtalk` and `slack` may have extra connections (`"primary": false`): they sync to `<inbox>/<kind>/<id>` with source key `<inbox_key>_<kind>_<id>` and default credentials `zeno-<domain>-<kind>-<id>-token|secret` / `ZENO_<DOMAIN>_<KIND>_<ID>_TOKEN|SECRET`. Feishu and WeCom have one connection per workspace; mail has one per workspace with several `accounts`. A saved connection keeps its `primary` flag while it stays in its workspace (to swap, delete and re-create). Extra connections never fall back to this machine's `gh` login or Git credential helper; they need their own stored token. Moving a connection to another workspace writes the credential names it used so far into its config, so its stored token keeps working.
- Moving a connection to another workspace or deleting it moves its old snapshot directory to `state/archived-snapshots/<timestamp>/<source_key>/`, so it never stays readable in the old workspace.
- `zeno-sync --only <connection id>` syncs one connection (several, separated by commas, side by side); `--only slack` syncs every Slack connection.
- **Older files.** The previous layout (`domains.<domain id>.<kind>`) is no longer read. `zeno-server` converts it automatically at start (each section becomes the primary connection `<domain>-<kind>` with the same snapshot directory, sync cursor and credential names; the original is backed up to `state/backups/sources-v2-<time>/`); to do it by hand run `zeno-runtime migrate-sources` (dry run) and `zeno-runtime migrate-sources --apply`. See [MIGRATING.md](MIGRATING.md).

| Type | Key settings |
| --- | --- |
| `feishu` | `lark-cli` profile, lookback, which item kinds to collect, `watch_chat_ids`, optional real-time events (`streams`, see below) |
| `wecom` | official `@wecom/cli` (`wecom-cli` profile / isolated `WECOM_CLI_CONFIG_DIR`) for todos, schedules, meetings, bot sessions and optional approvals; optional `stream_enabled` + `bot_id` + Bot Secret (`keychain_service` / `env_var`) for real-time AI Bot WebSocket messages (`wss://openws.work.weixin.qq.com`) |
| `gitlab` | `base_url`, token via `keychain_service` / `env_var`, `local_repo_roots` |
| `github` | `repos`, token via `keychain_service` / `env_var` (the primary connection falls back to `gh auth token`), optional `api_base` |
| `cnb` | `repos` (`owner/repo` or a pasted URL), token via `keychain_service` / `env_var`, the primary connection falling back to the git credentials of `credential_workdir`; reading PRs / issues needs `repo-pr:r`, `repo-issue:r`, `repo-basic-info:r` |
| `dingtalk` | enterprise internal app: `client_id`, app secret via `keychain_service` / `env_var`, `union_id` for your todos |
| `slack` | User OAuth Token via `keychain_service` / `env_var`, `watch_channels`, `exclude_channels`, `lookback_hours_initial` (1–168, default 24); see below |
| `mail` | IMAP or Exchange EWS accounts; password via Keychain / env (see [design/mail-collector.md](design/mail-collector.md)) |

**Feishu real-time events.** A Feishu connection's `config.streams` lists the events `feishu-events` receives through `lark-cli event consume`, using the connection's `profile` and writing to its workspace's inbox:

```json
"streams": [{"event_key": "im.message.receive_v1", "as": "bot", "enabled": true, "note": "messages to the bot"}]
```

`event_key` is unique within the connection, `as` is `bot`, `user` or `auto` (default), and an entry runs only while both it and the connection are enabled. `feishu-events` checks the configuration every few seconds and starts or stops streams by itself, so no restart is needed after a change; moving the connection to another workspace moves its events with it. Events never start the AI by themselves: [new message triage](background-services.md#new-message-triage) decides. Feishu sends message events only to bots, so your own private chats are checked every 2 minutes instead. (Before, they were `feishu_streams` in `config/events.json`; see [MIGRATING.md](MIGRATING.md).)

**Slack.** Each connection reads one Slack workspace with your own account, through an app you create there:

1. In **Settings → Sources**, add Slack and click **Create Slack app**. The page that opens is filled in already; pick your Slack workspace and confirm.
2. On the app's page, click **Install to Workspace** and allow access. Some companies need an administrator's approval first.
3. Open **OAuth & Permissions**, copy the **User OAuth Token** (it starts with `xoxp-`) and paste it into the connection. Bot tokens (`xoxb-`) do not work.

- **Read:** private messages, including group ones, messages that mention you, your own messages, threads you take part in, and everything in `watch_channels`. A few messages around a mention or one of yours are kept as context.
- **Not read:** other messages in channels, `@here` / `@channel` alone, and every conversation in `exclude_channels` (channel or person name). File contents are not downloaded.
- Zeno only reads; it never posts, reacts or marks anything as read in Slack. Details: [design/slack-source.md](design/slack-source.md).

Tokens only ever go into the system credential store (macOS Keychain / Windows Credential Manager) or an environment variable; the config holds the name. For example on macOS:

```zsh
read -s "PAT?GitLab PAT: " && security add-generic-password -U -a "$USER" -s "zeno-work-gitlab-token" -w "$PAT" && unset PAT
```

On Windows, tokens are stored in **Windows Credential Manager** (Control Panel → Credential Manager → Windows Credentials → Generic Credentials) as the entry `zeno.<service>` (user `zeno`), e.g. `zeno.zeno-work-gitlab-token`. Save them from the console (the token fields in **Settings → Sources** write there directly); you can inspect or remove an entry in Credential Manager.

On Linux (no Keychain) use the `env_var` you configured.

## Local repositories (`config/repos.json`)

The code repositories and folders each workspace works in. Work gets a repository only when you or Zeno name one; words in a task never pick one by themselves. A repository may be listed in several workspaces, and sessions of any workspace can use it.

```json
{
  "version": 1,
  "repos": [
    {"workspace": "work", "name": "svc", "path": "~/code/svc", "keywords": ["billing"], "cnb_repo": "org/svc", "edit_mode": "worktree"}
  ]
}
```

- `path` is absolute or starts with `~/`; the folder may be missing for now. `workspace` is a domain id or alias (omitted = the default domain; an unknown one is an error). `name` defaults to the folder name; `keywords`, `cnb_repo` and `edit_mode` (`worktree`, the default, or `direct`) are optional. `keywords` help Zeno tell repositories apart: use project names and aliases, not everyday words.
- `about` says in one line what the repository is for; Zeno picks a repository by it. The nightly memory run writes it, and also registers repositories you worked in (through Zeno, or with your own commits in the last 30 days next to registered repositories of the same remote owner). A line you change or clear and a repository you remove stay that way; `state/repo_learning.json` remembers them. `dreaming.mode` other than `propose` in `config/memory.json` turns this off.
- `verify` is the repository's coding-loop policy ([coding-loop.md](coding-loop.md)). It holds commands that run on this machine, so it can only be edited in the file: the console shows that it is set, keeps it on every save and refuses to change it.
- A file that cannot be read is an error everywhere, never "no repositories". The console then shows the error and refuses to save the list.
- Its predecessor `config/projects.yaml` is no longer read; `zeno-server` converts it once at start. See [MIGRATING.md](MIGRATING.md).

## WeChat queue and routing (`inbox/wechat/buckets.json`)

WeChat messages arrive as files you drop into `inbox/wechat/queue/` (JSON / JSONL / Markdown / TXT; format in [`inbox/wechat/README.md`](../inbox/wechat/README.md)). The next `zeno-sync` (or new message triage, seconds after a file appears while the desktop app runs) ingests them. A collector plugin (below) can supply them as well.

### Collector plugin (`wechat.plugin`)

A collector plugin is a program **you** install that hands Zeno new WeChat messages. It only supplies messages and a cursor; de-duplication, the privacy policy, redaction and routing stay in Zeno, before anything is stored. Zeno ships none.

In **Settings → Sources → WeChat → Collector plugin**, drop the plugin package (a `.zip`, no need to unpack it) into the page. Zeno checks that the package is complete and made for this computer, shows its name, version and SHA-256, and runs nothing until you click **Install**. Follow the steps the page shows, then switch the plugin on and save. Dropping a newer package upgrades it; if the new version does not work, the old one stays. A plugin runs with your user rights, so install packages only from people you trust. The saved settings are in `config/sources.json`:

```json
"wechat": {
  "enabled": true,
  "plugin": {"enabled": true, "options": {"account": "me"}, "lookback_hours_initial": 24, "max_messages_per_sync": 200}
}
```

| Key | Meaning |
| --- | --- |
| `enabled` | default `false`; needs an installed plugin |
| `options` | values for the options the plugin offers (shown in the page); no secrets |
| `lookback_hours_initial` | 1–720, default 24; used only while there is no cursor |
| `max_messages_per_sync` | 1–2000, default 200, counting stored messages only (denied chats do not use it up); the rest follows in the next sync |

Only the settings page can install a plugin; Zeno's chat tools can neither install nor configure one. Messages get ids `wx3:<digits>` or `wx4:<digits>`, depending on the plugin. The program is in `state/plugins/wechat-app/`, its own data in `state/plugins/wechat/`; **Uninstall** removes both. A failing plugin marks the WeChat source `partial`, keeps the cursor and never affects queue files; if it needs you to do something once, you get an alert, and the page shows the instructions. If the plugin does not report who was mentioned, mention-only chats need your group names in `triage_prescreen.self_aliases` (`config/events.json`); without them those messages are skipped and you get a warning. What else works depends on the plugin: files and images of a message are fetched when a to-do or task needs them, never for denied chats; `zeno_search_wechat` searches everything the plugin can read, else the messages already collected, both under the current privacy policy; and if the plugin names the files WeChat writes to, new messages arrive within seconds instead of every two minutes (Zeno.app watches them). To write and package a plugin, see [`docs/design/collector-plugins.md`](design/collector-plugins.md).

### Routing rules and privacy

Routing rules send a chat to a workspace by chat name (keywords, `re:` regex) or content. In the console and in chat these are just ordered rules `{workspace, chat_keywords, content_keywords, scoped_rules}`; chats that match nothing stay in the default workspace. On disk they are still stored in `inbox/wechat/buckets.json` (each rule is a named "bucket"; the names are kept stable because queue files may name a `bucket` explicitly and counters use them, and `ignore_chats` lives there too). Match order: each rule's `chat_keywords` → each rule's optional `scoped_rules` (`[{"chat_keywords": [...], "content_keywords": [...]}]` — chat name **and** content must both match; handy for routing only project-related messages from one private chat) → each rule's `content_keywords` → `default_bucket` (a rule of the default domain). Rules are tried in file order, and every save keeps that file in workspace order: rules are stably sorted by the domain order in `domains.json`, keeping your order within each workspace (so when a chat matches rules of two workspaces, the one listed first in `domains.json` wins). A save that reorders rules says so in its notice; an untouched save never reorders. A file written by an older version that is not in workspace order is sorted at server start only when that changes no known chat's workspace; otherwise the server logs a warning and leaves it until you review and save the routing rules.

The WeChat privacy policy in `config/wechat_policy.json` (blacklist — stop collecting and hide history; @me-only; redaction level; auto-ignore official accounts / file transfer / system notices) has built-in defaults and is best edited in the console.

## Console settings

Saves carry a version for conflict detection, back up to `state/backups/` first, and write atomically.

- **Sources** (**Sources & workspaces** once there is more than one workspace) — an **All** tab plus a tab per workspace with its sources, WeChat rules, Obsidian vault and local repositories; one draft for everything, saved in a single atomic request (`config/domains.json`, `config/sources.json`, `config/repos.json`, `inbox/wechat/buckets.json` and the WeChat privacy policy).
  - The shared **WeChat** card: on/off switch, privacy policy, a tester (type a chat name / text to see which domain it lands in and any overlaps; recent chats can be assigned to a domain or blacklisted in one click), and the collector plugin.
  - Per workspace: name, color, aliases, tag, default flag, Feishu / GitLab / GitHub / CNB / mail collectors, and the domain's WeChat routing rules.
  - Before saving you see which chats would move between domains. Domain `id` and inbox dir are read-only once created; domains that still have todos, collectors or recent messages cannot be deleted; aliases in use cannot be removed; switching the default domain asks twice.
- **AI engine** — mode (local CLI / webhook / paused), auto-detected CLIs (Claude Code, Codex, Antigravity, OpenCode …), model, effort, permission mode, coalescing window and timeout, a read-only connectivity test, and recent dispatch logs.
- **Status** — background jobs, new message triage, catch-up check, logs; in the desktop app also launch-at-login and tray options.
- **Language** — `zh-CN` or `en`, stored as `locale` in `config/runtime.json` (empty = auto: existing Chinese todos → `zh-CN`, else system locale, else `en`). It affects the console, desktop menus, notifications, Feishu cards, and the headings of newly created todo files.

## Runtime (`config/runtime.json`)

All keys optional: `http_proxy` (explicit outbound proxy used while reachable; when it is blank or unreachable, the OS system proxy on macOS / Windows is used if reachable, otherwise the connection is direct; an `HTTPS_PROXY` environment variable takes precedence over all of these; automatic proxy configuration (PAC) is not supported), `extra_path` (prepended to PATH for child processes, e.g. for `lark-cli`), `home_timezone` / `display_timezone`, `locale`, `logo` (your Zeno as drawn in the console; its background is the theme color, and paired phones follow both), `launchd_prefix` (launchd deployments only), `legacy_aliases` (see [MIGRATING.md](MIGRATING.md)), `task_runner` (see [coding-runners.md](coding-runners.md)), `chat_secret_paths`. The data folder itself is chosen by `ZENO_ROOT` / the desktop app (see [The data folder](#the-data-folder)).

## Dictation

The microphone button in the message boxes (shortcut `⌘⇧D`, or `Ctrl+Shift+D` on Windows and Linux) appears when Zeno finds something that can transcribe. There is nothing to switch on:

- **On your Mac** (macOS 26 or later): the app brings `zeno-speech`, which uses the system's speech recognition. Recordings stay on the Mac. macOS downloads the language once, on the first recording. If you run Zeno from source, build the helper with `node desktop/scripts/build-speech-helper.mjs` (needs Xcode 26).
- **With Google's [Gemini API CLI](https://ai.google.dev/gemini-api/docs/cli)** (`gemini-api`): the fallback, and the only choice on older macOS, Windows and Linux. Install it and set your own API key (`gemini-api auth login`, or the environment variable `GEMINI_API_KEY`). **Recordings then go to Google under that key**; the microphone button names the engine, and Zeno tells you each time a recording that your Mac should have transcribed went to the cloud instead.

The phone sends its recordings to the computer, which transcribes them in the same way. The language is the one of the console.

Environment variables for unusual installations: `ZENO_GEMINI_API_BIN` (path or name of the CLI) and `ZENO_SPEECH_BIN` (path of the helper). Design: [voice-input.md](design/voice-input.md).

## Todo files

Todo files are created on first write from a template with four sections; see [`todos/README.md`](../todos/README.md) and the inline token rules in the agent manual [`CLAUDE.md`](../templates/root/en/CLAUDE.md) (written into your data root).

### Tags

Add `#tag` labels to a todo's task line (for example `- [ ] **Buy groceries** #family`); quick add, `zeno_add_todo` (`tags`) and agents may write them. The Today list shows them as chips on the cards; click one to filter every list (queue, snoozed, done); `zeno_get_todos` returns `tags` and filters with `tag`. Adding or removing a tag never changes the todo's stable ID. Rules:

- `#` (or full-width `＃`) at the start of the line or after a space, an opening bracket or punctuation — never after a letter or digit, so `repo#12`, `C#` and `F#` are not tags.
- Then 1–32 letters, digits, CJK characters, `_`, `-` or `/`, starting with a letter or digit and containing at least one letter; the tag ends at a space, punctuation, a closing bracket, `*` or a backtick. `#12`, `##`, `# `, `#话题#` (double-hash) and HTML entities like `&#39;` are not tags.
- Nothing inside URLs or `code spans` counts, except the explicit form `` `#tag` ``. Tags work inside bold (`**Buy groceries #family**`). Child lines (sources, links, `关联：` refs) are never scanned.
- Matching is case-insensitive; the first spelling is shown.
