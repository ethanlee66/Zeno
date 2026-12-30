# Phase 3 `/api/config` contract (connections + WeChat routing)

Implementation contract between the backend and the console for
[lightweight-workspaces.md](lightweight-workspaces.md) Phase 3. This is a **breaking** change: `config/sources.json`
has a single shape (below), the console and the server ship together, and there is no compatibility with older
binaries or consoles.

## sources.json

```jsonc
{
  "version": 2,
  "connections": [ { "id", "kind", "label", "enabled", "workspace", "primary", "config" } ],
  "wechat": { },
  "schedule_hint": "…", "_comment": "…"            // any other top-level key is kept verbatim
}
```

A missing file (or one without `connections`) has no connections. A file still in the old layout (a top-level
`domains.<domain>.<kind>` map) is never read:
every loader (`sources::load`, `load_connections`, sync, events, the console) fails with an error that says to restart
Zeno or run `zeno-runtime migrate-sources --apply`, and `POST /api/config` refuses every save (`field: "sources"`) so a
console save can never mistake it for "no connections" and wipe it.

### Migration (`backend/src/migrations/sources_migration.rs`, the only code that understands the old layout)

- Runs automatically first in `settings_migration::run` at `zeno-server` start (log lines `settings migration: …`; a
  failure is a `settings migration warning` and leaves the file untouched), and by hand as
  `zeno-runtime migrate-sources [--dry-run | --apply]` (dry run by default; prints connection id / kind / workspace /
  enabled, never a config value).
- Each `domains.<key>.<kind>` section becomes the primary connection `<domain>-<kind>` of the resolved domain (an alias
  key resolves to its canonical id), `enabled` from the section, `label` = the root locale's default for the kind, and
  `config` = the section verbatim (minus `enabled`), including any in-file secret and mail `accounts[]`. Source keys,
  snapshot directories (`out_rel`), sync cursors and default Keychain / env names are therefore unchanged; nothing is
  renamed. `wechat`, `schedule_hint` and unknown keys are copied verbatim.
- A file carrying both `domains` and `connections`, an unknown domain key, two keys naming one domain, an unknown
  collector kind or a non-object section / collector → error, nothing written. A converted file the loader still rejects (e.g. an enabled GitLab without `base_url`, which
  the old loader rejected too) is written and the error is reported.
- The original is backed up to `state/backups/sources-v2-<timestamp>/sources.json`, then the file is written atomically
  under `config.lock`. A second run is a no-op (no backup).

## GET `/api/config`

```jsonc
{
  "connections": [                                 // sources::load_connections order (stable); [] when invalid
    {
      "id": "personal-github",                     // valid_connection_id; migrated ids are <domain>-<kind>
      "kind": "github",                            // feishu | wecom | gitlab | cnb | github | dingtalk | mail
      "label": "GitHub",
      "enabled": true,
      "workspace": "personal",                     // canonical domain id, always present
      "primary": true,                             // persisted; never re-assigned
      "config": { },                               // masked (secrets → "••••"), WITHOUT `enabled`
      "source_key": "personal_github",
      "out_rel": "inbox/personal/github"
    }
  ],
  "multi_instance_kinds": ["github", "gitlab", "cnb", "dingtalk"],
  "wechat_routing": [                              // derived view of inbox/wechat/buckets.json, in file order (= match order)
    {
      "bucket": "工作群",                           // hidden stable name (kept so explicit queue `bucket` values and history counts survive)
      "workspace": "work",                         // canonical domain id
      "chat_keywords": [], "content_keywords": [],
      "scoped_rules": [{ "chat_keywords": [], "content_keywords": [] }],
      "is_default": false                          // true for the default bucket (unmatched chats land here)
    }
  ]
}
```

`wechat` and `versions` (`versions.sources` covers sources.json incl. `wechat`; `versions.buckets` covers
buckets.json) keep their meaning; `sources_error` reports a sources.json the loader rejects (including the old layout),
`buckets_error` a buckets.json with invalid rules (they are left out of `wechat_routing`). `domains_source` is `file` or
`builtin` (no domains.json yet), `sources_source` `file` or `missing`. The former v1-shaped `sources` map,
`sources_format`, `sources_warning` and the raw `buckets` document view are gone: WeChat routing is read only as
`wechat_routing`.

## POST `/api/config`

- `sources` (the former v1-shaped map) and `buckets` (the former raw buckets.json document) are no longer accepted
  (`code: "invalid"`, `field: "sources"` / `"buckets"`); WeChat routing is saved only as `wechat_routing`.
- `connections`: the **full** ordered list `[{id?, kind, label?, enabled, workspace?, primary?, config}]`.
  - Requires `expected_versions.sources`.
  - `id` omitted → generated (`<workspace>-<kind>`, then `-2`, `-3`…). `workspace` omitted → default domain. Unknown
    workspace → validation error (never the default pool). `primary` omitted → true for the first connection of that
    `(workspace, kind)` and false otherwise; existing ids keep their stored `primary`.
  - Masked secret values (`••••`) keep the stored value of the same `id`.
  - A connection omitted from the list is removed.
  - Writes `version: 2` and `connections`, keeping `wechat` and unknown top-level keys. Backup + rollback as today. A
    save that changes nothing writes nothing.
  - Changing an existing connection's `workspace` (or deleting it): its old snapshot dir (`out_rel`) is moved to
    `state/archived-snapshots/<timestamp>/<old source_key>/` (never left readable in the old workspace); the response
    carries a notice. In the new workspace the connection has a new `source_key`, so it syncs from a fresh cursor.
    (Not covered: moving it back, or deleting and re-creating the same id, reuses the old `source_key` and so its old
    cursor in `state/sync_status.json`.)
  - Default credential names depend on the workspace (`zeno-<ws>-<kind>-token`, `ZENO_<WS>_<KIND>_…`, extras add the
    id; mail accounts `zeno-mail-<ws>-<account>`). When a save changes a connection's defaults (workspace move, or
    primary ↔ extra) and the connection names neither a `keychain_service` nor an `env_var`, the names it resolved to
    before (the old defaults) are written into its `config`, so the stored credential keeps resolving; mail accounts
    the same per account. Explicit names are never changed. Ids are
    not editable: a different id is a delete plus a new connection (no credential carried over).
  - Labels: an omitted label is the root locale's default for the kind.
  - A second feishu / wecom / mail connection in one workspace → validation error (multi only for `multi_instance_kinds`;
    mail uses `accounts[]`).
- `wechat_routing`: the **full** ordered list (same shape as GET; `bucket` optional for new entries).
  - Requires `expected_versions.buckets`.
  - Written to `inbox/wechat/buckets.json` (still the only on-disk WeChat routing truth). Order invariant, shared by
    every buckets.json write (`wechat_routing`, domain saves, startup migration): buckets are stably
    sorted by workspace in domain-registry order, keeping the submitted / stored order within a workspace. When a save
    reorders rules relative to the submitted list, or rewrites a stored file that was not in domain order, the response
    carries a notice. An unchanged list is a no-op even if the stored file is unsorted (an echo never changes classification);
    at startup `settings_migration` sorts an unsorted file only if no known chat changes workspace, else it logs a
    warning and leaves the file alone. Entries keep their `bucket` name; new entries get a unique name derived from the workspace label; exactly one
    `is_default` entry, which must be in the default domain (otherwise the existing default bucket rule applies);
    `ignore_chats` and other keys preserved. An unchanged list writes nothing.
- Response: `ok`, `versions`, `domains`, `wechat` (masked), `policy`, `notices` and the refreshed `connections` /
  `multi_instance_kinds` / `wechat_routing` (no raw `buckets` view).

## Other routes

- `POST /api/sources/test` additionally accepts `{connection_id}` (tests that stored connection) and, for a draft
  `{type, config}`, an optional `primary` (default `true`). Mail tests one account: `{type: "mail", account}` (draft) or
  `{type: "mail", domain, account_id}` (saved); there is no mail `{config}` form. An extra connection (`primary: false`, stored or draft)
  uses only its own stored credential: no fallback to this machine's `gh` login or Git credential helper; without one
  the test reports that no credential is configured. Sync applies the same rule to extra GitHub / CNB connections.
- `zeno_configure_source`: `auto_import_credential` defaults to `true` for a workspace's main connection and `false`
  for an extra one.
- `zeno-sync --only <connection_id>` syncs one connection (in addition to the existing values).
