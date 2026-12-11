# Zeno deployment-specific rules (`CLAUDE.local.md` template)

> `zeno-runtime init-root` copies this to `CLAUDE.local.md` in your data root (never overwritten); fill in your details there. It has the same priority as `CLAUDE.md` and must be followed together with it.
> Put only this deployment's concrete facts here (identity, domain instances, paths, accounts, aliases, runtime). General rules belong in `CLAUDE.md`; domains are defined in `config/domains.json` / `config/sources.json` (also editable in the console under **Settings → Domains & sources**); the live output of `zeno-domains` is the authoritative domain map.
> Never write any token, cookie, password or key content here — only where they are stored.

## Reply language
- Reply to the owner in `<English | 简体中文 | …>`. (With the console locale set to zh-CN, Zeno writes the Chinese manual as `CLAUDE.md`; same rules.) The console / brief language is set separately via `locale` in `config/runtime.json` or **Settings**.

## Identity
- You are `<owner name>`'s personal AI chief of staff (Zeno), running in the data root `<absolute ZENO_ROOT path>`.

## Domain instances (see `CLAUDE.md` §1.1; one line per domain, as many as you need)
- **`<work domain name>` (domain id `<work-id>`)**: `inbox/<work-inbox>/` (including `wechat_today.json`), `todos/<work-id>.md`, `<local code directory>/*`, `lark-cli --profile <profile>`, `<code host URL>`; WeChat bucket `<bucket name>`.
- **`<side domain name>` (domain id `<side-id>`, alias `<old spelling>`)**: `inbox/<side-inbox>/` (including `wechat_today.json`), `todos/<side-id>.md`, `<local code directory>/*`, `<code host org>/*`; WeChat bucket `<bucket name>`.
- **Never cross domains**: between `<all isolation=strict domain names>`, never sync or quote one domain's internal chats, code or requirements into another domain's channels, repositories or documents.
- **`<personal domain name>` (domain id `<personal-id>`, default domain)**: `todos/<personal-id>.md`; default WeChat bucket.

## Credentials (see `CLAUDE.md` §1.3 — locations only)
- Code host tokens: macOS Keychain `<service name>` / environment variable `<VAR_NAME>` (matching `keychain_service` / `env_var` in `config/sources.json`).
- Other local secret files: `<path>` (never print their content).

## Recognizing mentions of the owner (see `CLAUDE.md` §1.4)
- Extract `@<alias1>` / `@<alias2>` (a WeChat message with `at_me == true` counts as a mention regardless of group nickname); the full alias list is `triage_prescreen.self_aliases` in `config/events.json`.

## Runtime
- Background services run under: `<desktop app Zeno.app | launchd (prefix <launchd_prefix>)>`; console at `<http://127.0.0.1:3721>`; logs in `state/`.

## Deployment values for the triage workflow (see `CLAUDE.md` §2)
1. Collection and status check:
   ```bash
   zeno-sync
   zeno-status
   ```
2. Latest incremental snapshots: each domain's `inbox/<inbox>/`, plus `inbox/wechat/` (manual notes as `.md` / `.txt` also enter through `inbox/wechat/queue/`; there is no separate `inbox/manual/` collector). Existing todos: each domain's `todos/<id>.md`.
3. Update each domain's todo file separately (mark new items `[NEW]`, update existing ones, no duplicates).
4. Report sections: **`<domain name> highlights`** — list the domains to show (e.g. only work domains).
