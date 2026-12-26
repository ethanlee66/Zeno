# Phase 4 workspace merge: CLI and `POST /api/config/merge`

Contract for "merge a workspace back into the default space" ([lightweight-workspaces.md](lightweight-workspaces.md)
§5.2 / Phase 4). Backend: `backend/src/domain_merge.rs` (one table of steps, `STEPS`); the console wizard is built on
the HTTP route below.

## What a merge does

`<from>` disappears from `config/domains.json`; everything keyed by it is rewritten or moved into `<into>` (default: the
default space; it must be `isolation: normal`). The only thing kept for continuity is that every spelling that resolved
to `<from>` (id, label, short label, brief tag, aliases, inbox basename) becomes an alias of `<into>`, so append-only
history (usage ledgers, `events.log`, guard log, old WeChat message records, runner event logs) keeps resolving.

| Step (`STEPS` order) | Store | Action |
|---|---|---|
| `sources` | `config/sources.json` | `workspace` → into. Multi-instance kinds become extras (`primary: false`) when into already has a primary. Mail: accounts join into's mail connection (ids must not collide; credential names pinned). Second feishu / wecom → refused. A Feishu connection keeps its realtime `streams`. Default credential names pinned whenever they would change. |
| `snapshots` | `<inbox>/<kind>[/<id>|/<account>]`, `state/sync_status.json`, `state/seen_ids.json` | Snapshot dirs **moved** to the new `out_rel` (history stays searchable); `cursors` / `sources` / `daily_increments` and mail seen sets re-keyed. |
| `inbox` | `<from inbox_dir>/` | Remaining files move into into's inbox; `wechat_today.json` dropped; a name clash goes to `state/archived-snapshots/<stamp>/<from>/…` (notice). `domain` fields in moved JSON / JSONL rewritten. |
| `buckets` | `inbox/wechat/buckets.json` | `domain` → into; re-sorted by domain order (bucket names kept). |
| `events` | `config/events.json` | `coding_loop.auto_mode.domains.<from>` dropped (notice when from was auto and into is not); `coding_loop` / `coding_loop.general` / `auto_session_proposals` `domains` & `exclude_domains`: from removed (an include list that would become empty — i.e. "every space" — lists into instead). |
| `memory_config` | `config/memory.json` | `dreaming.domains`: same include rule. |
| `notes` | `config/notes.json` | from's vault becomes into's; both configured → refused. |
| `personas`, `hooks_bot` | `config/personas.json`, `config/hooks.json`, `config/bot.json` | domain references rewritten. |
| `skills` | `skills/local/*/SKILL.md` | front-matter `domains:` rewritten. |
| `guard_terms` | `config/domain_guard.json` | from's `extra_terms` dropped (normal spaces are not guarded). |
| `repos` | `config/repos.json` | from's entries get `workspace` = into, every other key kept. A path into already registers is folded into that entry: keywords united, into's other fields win (notice). |
| `todos` | `todos/<from>.md` | Every task appended to the same section of `todos/<into>.md` (🔴🟡🟢✅); each task line gets an explicit `` `id:<old id>` `` so ids never change; open top-level tasks get `#<tag>`. Any id already in into → refused. File removed. |
| `todo_archives` | `todos/archive/<from>-YYYY-MM.md` | Renamed, or appended to into's month. |
| `memory` | `memory/domains/<from>.md`, `…/<from>/{people,projects}/`, `memory/archive/<from>.md` | Into the pool: lines join the global layer (`MEMORY.md`, global pages, global archive) judged by the post-merge guard (fails closed: if the guard cannot run, e.g. the registry does not load, the step stops and nothing joins the global layer); lines naming another strict workspace never join it: a line naming exactly one strict workspace W moves into W's memory (same section / page of the same key / archive, id kept), one naming several goes to the global memory archive (`memory::plan_domain_into_global`, shared with `memory-merge-pool`); anything still left under the source's memory paths is preserved under `state/archived-snapshots/<stamp>/<from>/memory/…`. Into another normal space: appended to its domain memory. No `memory/domains/<from>*` left. |
| `state_dirs` | `state/{proposals,verifications,artifacts,outbox,attachments,task_groups,task_lessons,deliverables}/<from>/` | Moved to `/<into>/`, sub-directories (e.g. `verifications/<dom>/logs/`) merged recursively. Fixed-name entries merge by rule: `proposals/<dom>/auto_seen.idx` = union of `todo_ids` / `source_ids` (target first, capped at 500 newest like the writer), `proposals/<dom>/auto_guard.idx` = later `date` wins, OS junk (`.DS_Store`, `._*`, `Thumbs.db`), `*.lock` and byte-identical files = target kept. Only other same-name files are record collisions → refused; `domain` fields rewritten; content hashes of cards whose hash was valid re-derived. |
| `session_workspaces` | `<Zeno state dir>/session-workspaces/<from>/<card>/` | `<from>/` is shared by every data root on the machine, so only **this root's** card directories move to `…/<into>/` (the ids of from's cards plus directories its records point into, captured at plan time); other entries and loose files stay, and `<from>/` is removed only when empty. Pure renames, **not** copied to the backup. A same-named card dir → refused. Cards pointing at the legacy shared scratch dir `<from>/` itself keep that path (notice). Sending a pre-merge session back for rework may start a fresh CLI session (CLIs that key sessions by working directory). |
| `session_queues` | `state/sessions/queues/todo__<from>__*.json` | Renamed to `todo__<into>__*`. |
| `state_records` | top-level `state/*.json`, `state/chat_queue`, `state/chat_pending`, `state/memory`, `state/evolution`, `state/task_groups/*/` (`all/` = groups spanning workspaces), and in `state/zeno.db` the chats (header and live messages) and the meta of task sessions | `domain` / `workspace` / `default_domain` / `scope` / `todo_domain` values and task groups' `card_domains` values rewritten (also in moved records); maps keyed by domain (dream cursors, notes export, coalescing state in `brain_state.json`, merge hints) re-keyed. Conversations are rewritten in one transaction; their rows as they were are saved first to `sessions/` in the backup folder, and appear in `paths` as `state/zeno.db/chat_sessions/<id>` and `state/zeno.db/runner_sessions/<id>`. A database that cannot be read stops the merge. |
| `views` | `state/views/<from>/` | Deleted (temporary symlink views). |
| `domains` | `config/domains.json` | **Last write**: from removed, its spellings added to into's `aliases`. |
| `search_index` | `state/search.db` | Re-indexed (failure is a notice only). |

Every JSON record the merge rewrites (config files, moved snapshots, state records) also has string values that point
into a moved directory (relative or absolute: snapshot dirs, `<from inbox>/`, `state/<dir>/<from>/`, the task-session
directory) rewritten to the new location.

Safety net: the dry run also walks the data root (skipping backups, archives, locks, the search db, the conversation db, temporary views,
append-only logs and WeChat message history) and lists every remaining path whose name or file stem is a spelling of
`<from>` (or its inbox basename) that no step handles as a notice `unknown store, not migrated: <path>` (also in the
apply result), so a store added later is never silently left behind.

Left on purpose: append-only logs (`state/usage/*.jsonl`, `state/*.jsonl`, `*.log`, `inbox/wechat/` message history,
messages and events of task sessions, main-session messages before its live window); bucket names (stable names referenced by queue files and history counts); the
mail attachment cache (`state/attachments/_cache`, 24 h); paths mentioned inside todo / memory Markdown text.

## Refusals (checked before the first write; nothing is written)

`invalid`: from == into (or from is already a spelling of into), from is the default space, into is strict, invalid
`--tag`, an unloadable registry (`inbox_dir` must be `inbox/<name>[/…]`, never `inbox/wechat`). `not_found`: unknown from / into. `refused` (with `reasons[]`): from's `inbox_dir` overlapping (equal, nested or enclosing, case-insensitive) into's or any other workspace's, a second feishu /
wecom, colliding mail account ids, both spaces have an Obsidian vault, a todo id of from already in into, a state record
or todo-session queue / task-session directory of the same name in into, a snapshot target that already exists, a
spelling that would not resolve to into, a `repos.json` the loader refuses (or a `projects.yaml` not migrated yet), an invalid merged sources.json / registry. `busy` (with `reasons[]`): sync running (`sync.lock`), a chat
session of from running or with queued messages, a running task session or an executing card, a task group of from (or one with a card or its todo in from) being approved or summarized (its `task-group-*` lock held), a full-auto queue entry
or queued todo-session turns of from. `confirm_required`: from is strict and `allow_strict` is not set (`visibility[]` lists what becomes visible).

## Transaction

Apply takes `config.lock` → `buckets.lock` → `sync.lock` (+ the chat-session and task-group locks of from) → `todos-<from>.lock` /
`todos-<into>.lock` → `notes-config.lock` (memory file locks inside the memory step), re-runs every check, copies every
path it will touch to `state/backups/domain-merge-<from>-<stamp>/files/<same relative path>`, writes
`journal.json` there (frozen plan + done steps; owner-only permissions, it embeds the planned sources.json), then runs
the steps, marking each done (once all are done, the now-orphaned `todos-<from>.lock` is removed when nobody holds it).
Before a step writes, it is re-checked without writing against the stores as they are now, and the journal records it
as `current`: a refusal at that point (a store changed since the plan, e.g. a vault, a todo id or a queue file added on
the target) stops the merge before the step writes anything, as `write_failed` (earlier steps are written; the message
lists the reasons, the finished steps and the backup directory), and a step is never marked done while it reported a
refusal. Steps that write one file at once (`notes`, `projects`) refuse even as the `current` step. A rerun (same command, any spelling of from) after a crash or a refusal finds the
unfinished journal and resumes from it in the same backup directory; steps are idempotent. A resume keeps the frozen
plan and is checked like a fresh run for every step not done yet: work in flight (`busy`), refusals (only the `current`
step, which an interrupted run had begun, tolerates collisions with its own partial output) and, for a strict source,
`allow_strict` (`confirm_required`). A resume with a different `--into` / `--tag` is refused (`invalid`);
`domains.json` is rewritten as a transform of the current file, and the planned `sources.json` is written only if the
file still hashes as planned (else the step fails, nothing overwritten). There is no automatic rollback: on error the
message lists the finished steps and the backup directory.

An unfinished merge can be given up instead (`--abandon` / `abandon: true`): its journal gets `status: "abandoned"`
(plus `abandoned_at`) and stays in its directory for audit; no later run resumes it, and the next merge of that
workspace is planned fresh in a new backup directory. Abandoning rolls nothing back: to undo the finished steps, restore
the files from the backup's `files/` first (task-session directories are renamed, not backed up). Journal `status`:
`in_progress` | `done` | `abandoned`.

## Running services

The merge holds Zeno's locks, but background processes that already resolved the old registry can still write the old
workspace afterwards: an event-router run in progress (e.g. triage adding a todo it routed to `<from>` before the
merge), or `feishu-events` in the few seconds until it re-reads its configuration. Quit Zeno (or stop its background services)
before a CLI merge; after a console merge, restart the background services. The plan carries this notice.

## CLI

```bash
zeno-domains merge --from <id|alias> [--into <id>] [--tag <label> | --no-tag] [--allow-strict] [--apply] [--json]
zeno-domains merge --from <id|alias> --abandon [--json]
```

Dry run by default (prints actions, visibility for a strict source, notices); `--apply` writes; `--json` prints
`{ok, result}` / `{ok: false, error: {code, message, reasons?, visibility?}}`. Exit code 2 for a refusal, 1 for a failed
write. `--abandon` gives up the unfinished merge of `<from>` (exit code 2 with `not_found` when there is none) and prints
the steps it had finished and its backup directory. Bare `zeno-domains` / `zeno-domains --json` still print the domain map.

## `POST /api/config/merge`

Request:

```jsonc
{
  "from": "family",                 // id or any spelling
  "into": "personal",               // optional, default space when omitted
  "tag": "家庭",                     // omitted = default (#<from label> when valid); null = no tag; string = that tag
  "allow_strict": false,            // required true for a strict source
  "dry_run": true,                  // default true; false applies
  "abandon": false,                 // true: give up the unfinished merge of `from` (every other field ignored)
  "expected_versions": {"domains": "…", "sources": "…", "buckets": "…"}   // from GET /api/config; required to apply
}
```

Responses:

- Dry run `200`: `{ok: true, dry_run: true, plan, notices, versions}`.
- Apply `200`: `{ok: true, dry_run: false, result, notices, versions}`; `result` = plan fields + `backup`, `steps_done`.
- Abandon `200`: `{ok: true, abandoned: {from, into, backup, steps_done}, versions}`; `404` `not_found` when `from` has no
  unfinished merge.
- `plan` / `result`: `{from, into, from_label, into_label, strict, tag, aliases[], actions[{step, summary, paths[]}],
  visibility[] (strict only), notices[], resume}` — counts and relative paths, never config values or secrets; text in
  the data root's locale.
- Errors: `{ok: false, code, error, reasons?, visibility?, versions}` with status `400` (`invalid`,
  `confirm_required`), `404` (`not_found`), `409` (`conflict` — a version changed; `refused`; `busy`), `500`
  (`write_failed`).

Console flow: GET `/api/config` → dry run → show `actions` / `visibility` / `notices` (strict: explicit confirm sets
`allow_strict`) → apply with the GET versions → refresh `/api/config`.
