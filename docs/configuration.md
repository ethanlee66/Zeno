# Configuration

[简体中文](zh-CN/configuration.md)

Your configuration lives in the **data folder**, not in the code checkout; all paths below are relative to it. The repository only ships `*.example.*` templates (also embedded in the binaries). Everything below can be edited by hand or — for domains, sources, WeChat buckets, the WeChat privacy policy and the AI engine — in the console's **Settings**.

## The data folder

Resolution order (backend, CLIs, MCP server and desktop app): `ZENO_ROOT` (or `--root`; the desktop app's `dataRoot` setting comes right after the environment) → a legacy checkout that already holds `config/domains.json` (single-directory installs keep working) → `~/ZenoData`.

Set it up once — the desktop app does this on first launch (asking for the folder, defaulting to `~/ZenoData`, and reusing an existing `~/ZenoData` that already has `config/domains.json` without asking); from the command line:

```bash
backend/target/release/zeno-runtime init-root --root ~/ZenoData [--locale en|zh-CN]
```

`init-root` is idempotent: it creates `config/ state/ inbox/wechat/queue/ todos/ memory/`, seeds starter files only when absent (`CLAUDE.local.md`, `todos/README.md`, memory starters) and writes the managed agent manuals. It does **not** create `config/domains.json`: the console's first-run welcome or **Settings → Domains & sources** does (it shows the example as a template — "Using the example config; saving makes it yours"). `zeno-sync`, `zeno-domains` and `zeno-mcp` refuse to run until it exists. Optional files can be started from the templates in the checkout:

```bash
cp config/sources.example.json  ~/ZenoData/config/sources.json    # all collectors ship enabled=false
cp config/events.example.json   ~/ZenoData/config/events.json     # optional; built-in defaults when missing
cp config/brain.example.json    ~/ZenoData/config/brain.json      # optional; AI engine (also Settings → AI engine)
cp config/projects.example.yaml ~/ZenoData/config/projects.yaml   # optional
cp inbox/wechat/buckets.example.json ~/ZenoData/inbox/wechat/buckets.json   # optional; else every chat goes to the default bucket
```

Services started by the desktop app or the backend get `ZENO_ROOT` and the backend binary directory on `PATH`, so agents call bare `zeno-sync` / `zeno-status` / `zeno-domains`. In your own shell, export `ZENO_ROOT` and add `backend/target/release` to `PATH` to do the same.

### Agent manuals: managed `CLAUDE.md`, your `CLAUDE.local.md`

- `CLAUDE.md` in the data folder is **managed by Zeno**: generated from [`templates/root/en/CLAUDE.md`](../templates/root/en/CLAUDE.md) or [`templates/root/zh-CN/CLAUDE.md`](../templates/root/zh-CN/CLAUDE.md) (by `locale`) and rewritten — previous copy backed up to `state/backups/` — whenever the template shipped in the binaries changes. `AGENTS.md` and `GEMINI.md` are managed pointers to it. To take ownership of one of these files, delete its first line (the `zeno:managed` marker); Zeno never touches it again. A file without the marker is left alone.
- `CLAUDE.local.md` is **yours**: identity, aliases, domain instances, paths and accounts. Zeno seeds it once from [`CLAUDE.local.example.md`](../CLAUDE.local.example.md) and never rewrites it.
- The repository's own `CLAUDE.md` is a guide for coding agents working on Zeno itself, not the runtime manual.

## Domains (`config/domains.json`)

One object per domain; exactly one has `is_default: true` (messages that match no rule land there).

- `id` is the todo file stem (`todos/<id>.md`) and part of every todo's stable ID: **never rename it once in use**. Put old spellings and short names in `aliases`; every entry point (API, MCP, domain tags, buckets) resolves aliases.
- `isolation: "strict"` domains never share content with each other; `work: true` domains take part in work-type prescreening.
- `calendar: true` lets AI runs bound to that domain read the system calendar (`zeno_calendar_events`, macOS). When no domain sets it, only the default domain may.
- `inbox_dir` is the domain's snapshot directory; `short_label` is used in the console; `brief_tag` (kept under its historical name) is the domain's tag in the agent domain map (`[<brief_tag> · P0-P3]`).

Check the result with `backend/target/release/zeno-domains` (add `--json` for machine output).

## Collectors (`config/sources.json`)

Configure collectors under `domains.<domain id>`. Every template ships `enabled: false`; disabled collectors are skipped and make no network calls.

| Type | Key settings |
| --- | --- |
| `feishu` | `lark-cli` profile, lookback, which item kinds to collect, `watch_chat_ids` |
| `wecom` | official `@wecom/cli` (`wecom-cli` profile / isolated `WECOM_CLI_CONFIG_DIR`) for todos, schedules, meetings, bot sessions and optional approvals; optional `stream_enabled` + `bot_id` + Bot Secret (`keychain_service` / `env_var`) for real-time AI Bot WebSocket messages (`wss://openws.work.weixin.qq.com`) |
| `gitlab` | `base_url`, token via `keychain_service` / `env_var`, `local_repo_roots` |
| `github` | `repos`, token via `keychain_service` / `env_var` (falls back to `gh auth token`), optional `api_base` |
| `cnb` | `repos` (`owner/repo` or a pasted URL), token via `keychain_service` / `env_var`, falling back to the git credentials of `credential_workdir`; reading PRs / issues needs `repo-pr:r`, `repo-issue:r`, `repo-basic-info:r` |
| `dingtalk` | enterprise internal app: `client_id`, app secret via `keychain_service` / `env_var`, `union_id` for your todos |
| `mail` | IMAP or Exchange EWS accounts; password via Keychain / env (see [design/mail-collector.md](design/mail-collector.md)) |

Tokens only ever go into the system credential store (macOS Keychain / Windows Credential Manager) or an environment variable; the config holds the name. For example on macOS:

```zsh
read -s "PAT?GitLab PAT: " && security add-generic-password -U -a "$USER" -s "zeno-work-gitlab-token" -w "$PAT" && unset PAT
```

On Windows, tokens are stored in **Windows Credential Manager** (Control Panel → Credential Manager → Windows Credentials → Generic Credentials) as the entry `zeno.<service>` (user `zeno`), e.g. `zeno.zeno-work-gitlab-token`. Save them from the console (the token fields in **Settings → Domains & sources** write there directly); you can inspect or remove an entry in Credential Manager.

On Linux (no Keychain) use the `env_var` you configured.

## WeChat queue and buckets (`inbox/wechat/buckets.json`)

WeChat messages arrive only as files you drop into `inbox/wechat/queue/` (JSON / JSONL / Markdown / TXT; format in [`inbox/wechat/README.md`](../inbox/wechat/README.md)). The next `zeno-sync` (or the desktop app's Watch) ingests them.

Bucket rules map chat names (keywords, `re:` regex) → bucket → domain. Match order: each bucket's `chat_keywords` → each bucket's optional `scoped_rules` (`[{"chat_keywords": [...], "content_keywords": [...]}]` — chat name **and** content must both match; handy for routing only project-related messages from one private chat) → each bucket's `content_keywords` → `default_bucket` (derived from the default domain). Bucket priority follows domain order in `domains.json`, then bucket order within the domain.

The WeChat privacy policy (blacklist — stop collecting and hide history; @me-only; redaction level; auto-ignore official accounts / file transfer / system notices) has built-in defaults and is best edited in the console.

## Console settings

Saves carry a version for conflict detection, back up to `state/backups/` first, and write atomically.

- **Domains & sources** — one draft for everything, saved in a single atomic request (`config/domains.json`, `config/sources.json`, `inbox/wechat/buckets.json` and the WeChat privacy policy).
  - The shared **WeChat** card: on/off switch, privacy policy, a tester (type a chat name / text to see which domain it lands in and any overlaps; recent chats can be assigned to a domain or blacklisted in one click), and collapsed advanced settings.
  - Per domain: name, color, aliases, tag, isolation, default flag, Feishu / GitLab / GitHub / CNB / mail collectors, and the domain's WeChat buckets.
  - Before saving you see which chats would move between domains. Domain `id` and inbox dir are read-only once created; domains that still have todos, collectors or recent messages cannot be deleted; aliases in use cannot be removed; switching the default domain asks twice.
- **AI engine** — mode (local CLI / webhook / paused), auto-detected CLIs (Claude Code, Codex, Antigravity, OpenCode …), model, effort, permission mode, coalescing window and timeout, a read-only connectivity test, and recent dispatch logs.
- **Status** — background jobs, prescreen fallback, logs; in the desktop app also launch-at-login and tray options.
- **Language** — `zh-CN` or `en`, stored as `locale` in `config/runtime.json` (empty = auto: existing Chinese todos → `zh-CN`, else system locale, else `en`). It affects the console, desktop menus, notifications, Feishu cards, and the headings of newly created todo files.

## Runtime (`config/runtime.json`)

All keys optional: `http_proxy` (injected into collector child processes only while reachable), `extra_path` (prepended to PATH for child processes, e.g. for `lark-cli`), `home_timezone` / `display_timezone`, `locale`, `launchd_prefix` (launchd deployments only), `legacy_aliases` (see [MIGRATING.md](MIGRATING.md)), `task_runner` (see [coding-runners.md](coding-runners.md)), `chat_secret_paths`. The data folder itself is chosen by `ZENO_ROOT` / the desktop app (see [The data folder](#the-data-folder)).

## Todo files

Todo files are created on first write from a template with four sections; see [`todos/README.md`](../todos/README.md) and the inline token rules in the agent manual [`CLAUDE.md`](../templates/root/en/CLAUDE.md) (written into your data root).
