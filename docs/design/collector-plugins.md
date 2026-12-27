# Collector plugins (`zeno-collector-v1`)

> Status: v1, 2026-12-22; optional additions 2026-12-27 (`watch`, `chat_aliases`, `attachment` + `fetch`, `search`,
> `id_prefix`). A plugin that knows none of them keeps working unchanged. The contract between Zeno and an external executable that supplies messages.
> No credentials or personal data in this file; examples are placeholders.

## 1. Goal and scope

Some message sources need software Zeno does not ship. A **collector plugin** is a package the owner drops into the
settings page; the program inside only hands over new messages and a cursor. Everything that decides who may see what
stays in Zeno: de-duplication, privacy policy, redaction, workspace routing, storage, triage.

v1 supports one channel, `wechat` (`wechat.plugin` in `config/sources.json`). The envelope carries `channel`, so other
channels can be added without a new protocol. Out of scope: sending, backfill, realtime streams (a
plugin may name files to watch instead, §3.3).

Rejected alternatives: attaching a third-party MCP server to agents (bypasses workspace isolation and `deny_chats`);
extending the queue drop folder (no cursor, no health, no `direction` / `at_me`).

## 2. Configuration

```json
"wechat": {
  "enabled": true,
  "plugin": {
    "enabled": true,
    "options": {"account": "me"},
    "lookback_hours_initial": 24,
    "max_messages_per_sync": 200
  }
}
```

- The config never names a program: what runs is the installed package (§6). Switching the plugin on without one is
  refused (field `wechat.plugin.enabled`).
- `options`: text values for the options the package declares; anything else in it is ignored. No secrets.
- `lookback_hours_initial` 1–720 (default 24): only used while there is no cursor.
- `max_messages_per_sync` 1–2000 (default 200): Zeno pulls pages until this many messages were **stored** or `has_more`
  is false; the rest follows in the next sync. Messages the policy drops do not count, otherwise a busy denied chat
  would use the batch up. Pages are not cut, so a batch may end slightly above the maximum.
- The privacy policy is `config/wechat_policy.json`; plugins never see it. While the policy of an older version still
  has to be moved there, nothing is pulled.
- Installing a package runs code as the owner, so **only the console settings page installs one**. The chat setup tool
  refuses any `plugin` key and has no way to install.

## 3. Protocol

`<command> [--<option>=<value> …] <subcommand>`, never through a shell; JSON on stdin / stdout, UTF-8, diagnostics on stderr. Exit 0 = the JSON on stdout is
the answer (including a structured `error`). Any other exit code or non-JSON output is a plugin failure. Unknown JSON
fields are ignored by both sides.

Environment set by Zeno: `ZENO_COLLECTOR_PROTOCOL=1`, `ZENO_PLUGIN_STATE_DIR` (private directory for this plugin,
`<root>/state/plugins/wechat`, mode 0700, created by Zeno). `ZENO_ROOT` is **not** passed. Agent/session variables are
stripped like for runner plugins.

### 3.1 `manifest` (timeout 10 s)

```json
{"protocol": "zeno-collector-v1", "id": "my-collector", "label": "My collector", "version": "0.1.0", "channel": "wechat"}
```

`protocol` and `channel` must match exactly. `id`: `[a-z0-9][a-z0-9-]{0,47}`.

### 3.2 `check` (timeout 30 s)

```json
{"state": "ready", "message": "…", "hint": "…", "commands": ["…"], "warnings": ["…"], "choices": {"account": ["me", "work"]}}
```

`state`: `ready` | `setup_required` (the owner has to do something once; `hint` explains it, `commands` are lines to run
in the owner's own terminal, shown for copying and never executed by Zeno) | `tool_missing` | `error`. Never prompts,
never starts a login, never collects a key. `choices` (optional, in every state) lists the values available on this
computer for options of type `choice`.

### 3.3 `pull` (timeout 120 s)

stdin: `{"cursor": null | {…}, "since": 1766400000, "limit": 200}`. `cursor` is whatever the last committed page
returned; `since` (Unix seconds) applies only when `cursor` is null.

Zeno starts new pages during the first 60 s of a sync only, and every page gets the full 120 s. A long backlog therefore
continues in the next sync instead of ending in a page that is killed halfway.

```json
{
  "messages": [{
    "id": "1000000000000000001", "timestamp": 1766400000,
    "chat_id": "100@chatroom", "chat_name": "Team", "chat_type": "group",
    "sender": "Alice", "direction": "in", "msg_type": "text", "content": "…",
    "quoted": "Bob：…", "at_me": true, "at_all": false,
    "chat_aliases": ["Team A"], "attachment": {"any": "object"}
  }],
  "chats": [{"chat_name": "Team", "chat_id": "100@chatroom", "chat_type": "group", "chat_aliases": ["Team A"], "last_at": 1766400000}],
  "cursor": {"any": "object"},
  "has_more": false,
  "watch": ["/absolute/path/to/messages.db"],
  "warnings": []
}
```

| field | rule |
| --- | --- |
| `id` | required, decimal digits only, 1–20, stable for the same message; Zeno stores `<id_prefix>:<id>` (§6, `wx4` unless the package says otherwise) |
| `timestamp` | required, Unix seconds > 0 |
| `chat_name` | required, non-empty |
| `chat_type` | `group` \| `p2p` \| `official` \| `system`; anything else is treated as `p2p` |
| `direction` | `in` \| `out`, required (`out` = sent by the owner) |
| `msg_type` | free text, `system` marks a system notice |
| `quoted` | optional; for a reply, the message it quotes (`<author>：<text>`), **not** repeated in `content`. Zeno stores it after the content as `引用：…` but never looks for mentions in it |
| `at_me`, `at_all` | optional; send `false` when `content` holds other people's words (a merged forward); when `at_me` is absent Zeno looks for the configured self aliases in the text. Without any alias, messages of mention-only groups cannot be judged: they are skipped, counted and reported as a warning, and the plugin test warns beforehand |
| `chat_aliases` | optional, on messages and chats: up to 8 other names of the chat (nickname, remark, account name). The privacy lists judge them like the chat name, so a chat stays denied after it was renamed. They are not stored with the message; those of `chats` are kept in the routing page's chat list (§4) |
| `attachment` | optional object ≤ 2 KiB on a message that is a file or an image: whatever the plugin needs to find it again (§3.4). Stored with the message, never interpreted. The content names what it is: a line `[文件] <file name>`, or `[图片]` for an image |
| `watch` | optional, on the last page of a sync: up to 64 absolute paths of files that change when new messages arrive. Zeno's supervisor watches them and syncs WeChat within seconds of a change; nothing is read from them. While all of them are watched the regular poll drops from every 2 to every 5 minutes. Empty or absent = polling only |
| `chats` | optional, at most 1000 chats (quiet groups too) for the routing page and its chat picker |
| `cursor` | required object, ≤ 64 KiB |

A row breaking a required rule is skipped and counted; the page still commits (one bad row must not stop collection),
and the count is reported as a warning.

**Delivery is at least once.** Zeno stores the cursor only after the page's messages are written. A plugin must return
the same messages again when called with the same (older) cursor, and may discard them only once it is called with the
newer cursor. Zeno drops repeats by `id`.

`fetch` and `search` (§3.4, §3.5) may run while a `pull` is running, and several at once: a plugin has to lock what it
shares between processes.

Structured failure (exit 0): `{"error": {"state": "setup_required|tool_missing|error", "message": "…", "hint": "…", "commands": []}}`.
The cursor is kept.

### 3.4 `fetch` (optional, timeout 30 s)

Only for packages that declare the capability `fetch` (§6). Zeno asks when a to-do or a task card needs the file, never
while syncing or while a list is shown, and never for a chat the privacy lists deny. Working directory: a private, empty
folder that Zeno deletes afterwards.

stdin: `{"attachment": {…}, "id": "1000000000000000001", "chat_id": "100@chatroom", "timestamp": 1766400000, "max_bytes": 20971520, "max_files": 5}`.
`attachment` is the object of the message, or `{}` when a file or image message of the plugin came without one.

The plugin **copies** what it found into the working directory and answers

```json
{"match": "exact", "files": [{"path": "1", "name": "report.pdf", "modified": 1766400000}]}
```

| field | rule |
| --- | --- |
| `files` | at most 5. `path`: a plain file name in the working directory (no folder, no link). `name`: the name to show. `modified`: optional Unix seconds, shown when the owner has to choose |
| `match` | `exact` (certainly this file), `size_time` (one of several, chosen by size and time) or `ambiguous` (the owner picks, best guess first). Several files are always `ambiguous` |

Nothing found: `{"files": [], "reason": "not_found" | "too_large" | "unsupported", "size": 0}`. `not_found` is looked for
again when the message is referenced again (the file may be downloaded later). A failure of the plugin counts as
`not_found`. Files above `max_bytes` are refused by Zeno as well.

### 3.5 `search` (optional, timeout 60 s)

Only for packages that declare the capability `search` (§6): looks through everything the source holds, also from before
Zeno collected it. Without it, and when it fails, `zeno_search_wechat` searches the collected messages.

stdin: `{"keyword": "rollout", "chat": "Team", "since": 1766400000, "limit": 1000}`. `keyword` (part of the text) or `chat`
(part of a name, alias or id) may be empty, never both; `since` 0 = no lower bound. The answer is
`{"messages": [ … ]}`: the newest `limit` matches in any order, as in `pull`. `limit` is far more than Zeno shows, because
matches from denied chats and other workspaces are dropped afterwards. While a chat answer is being prepared Zeno waits
only 10 s and goes on without the result.

Search results take the same way as collected messages (§4: policy, mentions, redaction, routing). Zeno then keeps those
of the workspace that asked and, because redaction may have removed the keyword, checks it again. Nothing is stored,
neither seen ids nor cursor change.

## 4. What Zeno does with a page

For every row of `pull`, in this order: validate → skip ids already seen (`seen["wechat:plugin"]`) → drop `official` /
file-transfer (`filehelper`) / `system` rows according to the policy → `deny_chats` / `allow_chats` /
`mention_only_chats` on the chat name, `chat_id` **and** `chat_aliases` (invalid pattern = denied) → redact with `redaction_mode` →
classify with the workspace routing rules → append to `inbox/wechat/processed-<day>.jsonl` with
`source: "plugin"`. This is the same outcome as for every other WeChat source.

The names of recent chats, denied ones included, go to `state/wechat_plugin_chats.json` for the routing page only: `GET
/api/rules` lists the newest 200 with their routing, the chat picker (`GET /api/wechat/chats`) all of them by name (the
owner has to see a chat to change its rule); agents are never pointed at that file, and the chat setup tool leaves
denied chats out (mention-only chats stay, their mentions are visible anyway). It lists chats only while WeChat and
the plugin are switched on. The aliases of a chat are kept in that file only and shown
nowhere. They also decide, together with name and id, whether messages collected earlier may still be found or their
attachments fetched after a rule was tightened.

The files to watch are in `state/wechat_plugin_watch.json`, replaced after every sync that reached the last page.

Denied and redacted content never reaches a log, `latest.json`, the search index or a warning. Plugin stderr and error
messages go through the secret redaction used for runner plugins and are length-limited.

Results (`sync_status.sources.wechat`): `plugin_new_count`, `plugin_state` (`disabled` | the states of §3.2 |
`plugin_error`), `plugin_message`, `plugin_backlog`; the cursor lives in `cursors.wechat_plugin` as
`{"command_id": "<manifest id>", "cursor": {…}}`. Another manifest id starts from `since` again. Failures make the
channel `partial` and never touch the queue import or its results.

`wx3:` and `wx4:` ids are accepted everywhere alike (source lines in todos, evidence, message context, drafts, console).
Whether a message came from a plugin is told by `source: "plugin"`, not by its id.

## 5. Console

Settings → Sources → WeChat → **Collector plugin**. Nothing installed: a drop zone (or a file picker). A dropped package
is checked first, then a dialog shows name, version, size and SHA-256 and asks for confirmation; only **Install** runs
anything. Installed: name, version and state, the steps still needed with copyable commands, **Check again**, the
package's options, the switch, first look-back and batch size, **Uninstall**. Dropping another package upgrades. The
recent-chat list uses the plugin's `chats` while the plugin is enabled: they change only with a sync, so saving a change
to an enabled plugin and **Refresh** in that list both sync WeChat first. The list also shows why the last sync failed
(`plugin` in `GET /api/rules`), because a `ready` check does not prove that messages can be read.

## 6. Package and installation

A package is a `.zip` with `plugin.json` at the top (or inside one top-level folder, for a package that was unpacked and
zipped again; `__MACOSX`, `.DS_Store` and `._*` are ignored):

```json
{
  "protocol": "zeno-collector-v1", "channel": "wechat",
  "id": "my-collector", "label": "My collector", "version": "0.1.0",
  "os": "macos", "arch": "aarch64",
  "command": "my-collector",
  "id_prefix": "wx4", "capabilities": ["fetch", "search"],
  "files": [{"path": "my-collector", "sha256": "<64 hex>", "executable": true}, {"path": "LICENSE.txt", "sha256": "<64 hex>"}],
  "options": [
    {"key": "account", "label": "Account", "type": "choice"},
    {"key": "data-dir", "label": "Data folder", "type": "text", "help": "Only when it is not in the default place"}
  ]
}
```

| rule | |
| --- | --- |
| `os` / `arch` | `macos` \| `windows` \| `linux`; `aarch64` \| `x86_64`. Must match the running Zeno |
| `files` | every file except `plugin.json`, each with its SHA-256; an unlisted, missing or changed file refuses the package |
| `path` | relative, `/` between folders; letters, digits, `.`, `_`, `-`; no part starts with `.` |
| `command` | one of `files`, `executable` |
| `id_prefix` | optional, `wx3` or `wx4` (default). Two plugins that give the same message the same number may share one; it must not change between versions |
| `capabilities` | optional list; `fetch` and `search` are known, others are ignored |
| `options` | at most 8; `key` `[a-z][a-z0-9-]{0,31}`; `type` `choice` (values come from `check.choices`) or `text` |
| limits | 64 MB zipped, 256 MB unpacked, 64 files |

The checksums show that a package arrived complete and unchanged, **not who made it**: the dialog tells the owner to
install packages only from people they trust.

Installed files live in `state/plugins/wechat-app/<sha12>-<time>/`, `state/plugins/wechat-app/current.json` names the
active one, and the plugin's own data stays in `state/plugins/wechat/` across upgrades. Zeno unpacks to a new folder and
runs `manifest` (id and version must match `plugin.json`) and `check`. Only then does `current.json` switch. An upgrade
that gives no valid answer, or reports `tool_missing`, is dropped and the old version stays. The previous version's
folder is kept until the next install, so a sync that is running keeps its program.

| endpoint | |
| --- | --- |
| `GET /api/wechat/plugin` | `{"ok": true, "installed": null \| Installed}` |
| `POST /api/wechat/plugin/inspect` | body = the zip (`application/octet-stream`). Checks it, stores and runs nothing. `{"ok": true, "package": {"id", "label", "version", "size", "sha256"}, "installed": null \| Installed}` |
| `POST /api/wechat/plugin/install?sha256=<hex>` | same body; `sha256` is the value the owner confirmed. `{"ok": true, "installed": Installed, "check": Check}` |
| `POST /api/wechat/plugin/test` | `{"options": {…}}` (a draft). Runs the installed program's `manifest` and `check`; touches neither sync state nor cursor. `{"ok": <ready>, "check": null \| Check, "error": null \| "…"}` |
| `POST /api/wechat/plugin/uninstall` | `{}`. Refused while the saved config has the plugin on. Removes the program and `state/plugins/wechat/`. `{"ok": true, "installed": null}` |

`Installed` = `{"id", "label", "version", "sha256", "installed_at", "options": [{"key", "label", "type", "help"}]}`;
`Check` = `{"state", "message", "hint", "commands": [], "warnings": [], "choices": {"<key>": ["…"]}}`. Refusals are `400`
(`413` when too large) with `{"ok": false, "error": "…"}`.
