# Mail collector

> **Summary:** Read-only IMAP and Exchange (EWS) mail collection into the per-domain pipeline — several accounts per domain, metadata plus a short cleaned snippet only, never sending, moving, flagging or marking mail as read.

Status: phase 1–3 (backend config, IMAP and EWS providers, normalization, pipeline/triage, console account editor).

## Goals

- Read-only ingestion of email into the existing per-domain pipeline (prescreen → single-shot triage → todos /
  brief), with **several accounts per domain** and strict domain isolation.
- Keep only what triage needs: metadata plus a short cleaned snippet. Never raw messages, full bodies or
  attachment contents.
- Never send, move, flag, delete or mark mail as read.

## Configuration

`config/sources.json` → `domains.<id>.mail`:

```json
{
  "enabled": true,
  "accounts": [
    {
      "id": "main", "label": "Work mail", "enabled": true,
      "provider": "imap", "host": "imap.example.com", "port": 993, "tls": "implicit",
      "username": "you@example.com", "auth": "password",
      "keychain_service": "zeno-work-mail-main", "env_var": "ZENO_WORK_MAIL_MAIN_PASSWORD",
      "folders": [], "include_sent": true, "lookback_days_initial": 14, "max_messages_per_sync": 100,
      "self_aliases": ["alias@example.com"]
    }
  ]
}
```

An on-premises Exchange account (IMAP disabled) uses EWS instead:

```json
{
  "id": "exchange", "label": "Exchange", "enabled": true, "provider": "ews",
  "host": "mail.example.com", "ews_url": "https://mail.example.com/EWS/Exchange.asmx",
  "username": "you@example.com", "auth": "ntlm",
  "keychain_service": "zeno-work-mail-exchange", "env_var": "ZENO_WORK_MAIL_EXCHANGE_PASSWORD",
  "folders": [], "include_sent": true, "lookback_days_initial": 14, "max_messages_per_sync": 100
}
```

- `accounts` is an `object_list` field in `backend/assets/collector-schema.json` (nested `item_fields`). The config
  API validates it: `id` is a slug (`[a-z0-9][a-z0-9_-]{0,31}`) unique within the domain; `provider` (`imap` |
  `ews`), `tls` (`implicit` | `starttls`) and `auth` (IMAP: `password` | `xoauth2`; EWS: `ntlm` (default) |
  `basic`) are enums; `username` and a credential location (`keychain_service` or `env_var`) are required for
  enabled accounts, plus `host` (IMAP always; EWS unless `ews_url` is set). `ews_url` must be an `https://` URL
  without embedded credentials; when empty it is derived as `https://{host}/EWS/Exchange.asmx`. EWS `username` is
  a UPN (`you@example.com`, sent as the NTLM user with an empty domain) or `DOMAIN\user`.
- The secret (an app password / client authorization code, or an XOAUTH2 access token) lives in the macOS Keychain
  or an environment variable; the config only names where. It is never logged, echoed in errors or stored.
- `folders` empty → INBOX + the Sent folder (SPECIAL-USE `\Sent`, then common names such as `Sent`,
  `Sent Messages`, `Sent Items`, `[Gmail]/Sent Mail`, `已发送`). Names may be given in UTF-8; they are matched
  against the server's LIST and encoded to modified UTF-7 when needed.
- `max_messages_per_sync` applies per folder; the newest messages win and skipped ones are reported as warnings.

Each account expands into one logical collector:

| | |
|---|---|
| source key | `{inbox_key}_mail_{account_id}` (status, health, catch-up fingerprints) |
| snapshot | `<inbox>/mail/<account_id>/latest.json`, mode 0600 |
| seen namespace | `mail:{domain}:{account_id}` in `state/seen_ids.json` |
| cursor | `state/sync_status.json` `cursors[source_key].folders[<folder>]`: IMAP `{uidvalidity, last_uid}`; EWS `{last_received, ids_at_last}` |

A changed UIDVALIDITY resets the folder cursor and resyncs the `lookback_days_initial` window; records are
de-duplicated by `message_id_hash`, so resynced or multi-folder copies do not reappear as new.
`zeno-sync --only mail` syncs just the mail collectors; prescreen runs it when any mail account is enabled.

## Providers

`sync::mail::MailProvider` (folders / fetch_new with an opaque per-folder cursor / close) and `ProviderKind`:

1. **IMAP** (now): hand-written client over rustls (ring + webpki roots; no OpenSSL / native deps).
2. **EWS** (now): Exchange on-premises (2013 – 2019) where IMAP is disabled; see below.
3. **Microsoft Graph**: OAuth via the planned OAuth module (token refresh); cursor = delta link.
4. **Local Mail.app**: read the local store for accounts without remote access.

Unimplemented providers are rejected at config validation with a clear message.

## Read-only guarantees (IMAP)

- `check_read_only` allow-lists the verbs that may reach the socket: CAPABILITY, ID, STARTTLS, LOGIN,
  AUTHENTICATE, LIST, EXAMINE, UID SEARCH, UID FETCH (`BODY.PEEK` / metadata only), NOOP, LOGOUT. SELECT, STORE,
  EXPUNGE, APPEND, COPY, MOVE and flag-setting `BODY[]` / `RFC822` fetches are refused before sending.
- Folders are opened with EXAMINE (read-only), bodies fetched with `BODY.PEEK[]` (partial `<0.512K>` above 2 MB).
- STARTTLS is mandatory when `tls = starttls`; plaintext login is never attempted.
- 20 s connect / read / write timeouts; literals above 40 MB are rejected.
- RFC 2971 `ID` is sent when advertised (some providers refuse EXAMINE otherwise) with the generic client name
  `Zeno` only.
- The connection test (`/api/sources/test`, type `mail`) logs in and runs LIST only (EWS: see above); see Console below.

## EWS provider

- **Transport**: `sync::mail::http`, a minimal HTTP/1.1 client that owns exactly one kept-alive rustls connection
  (ALPN pinned to `http/1.1`, 20 s connect / read / write timeouts, chunked and Content-Length framing, 100 MB
  response cap). NTLM authenticates the TCP connection and does not work over HTTP/2, and a pooled client
  (reqwest) cannot guarantee the type 1 and type 3 requests share a socket — so the handshake is done by hand on
  that one connection. If the server closes the connection (keep-alive timeout, `Connection: close`) the next
  request reconnects and re-authenticates once; a 401 on an authenticated connection triggers one re-handshake.
- **NTLM** (`sync::mail::ntlm`): NTLMv2 only — NEGOTIATE → CHALLENGE (target info and server timestamp kept) →
  AUTHENTICATE with NTProofStr over the blob (NT hash = MD4(UTF-16LE password) via the pure-Rust `md4` crate,
  HMAC-MD5 via `hmac` + `md-5`; zero LMv2 when the server sends a timestamp). No signing, sealing, key exchange
  or MIC. Unit tests reproduce the MS-NLMP §4.2.4 vectors (NTOWFv2, LMv2, NTProofStr, SessionBaseKey). `basic`
  sends `Authorization: Basic` on every request (https only). A 401 after the type 3 message → `auth_failed`;
  connect / TLS failures → `error`.
- **Read-only allow-list**: every envelope is parsed before sending (`ews::check_read_only`); the single
  operation inside `soap:Body` must be `FindFolder`, `GetFolder`, `FindItem` or `GetItem` in the messages
  namespace, and mutating elements (`ItemChanges`, `SetItemField`, `IsRead`, `ToFolderId`, …) are refused
  anywhere. `CreateItem`, `SendItem`, `UpdateItem`, `DeleteItem`, `MoveItem`, `CopyItem`, `MarkAsJunk`,
  `SyncFolderItems`, … can never be sent. `GetItem` does not change the read state.
- **Folders**: distinguished `inbox` and `sentitems` (Sent Items, `is_sent`), read with `GetFolder` at connect
  (this first request also authenticates). When `folders` is configured, `FindFolder` (Deep, mail folders only)
  resolves display names to folder ids.
- **Incremental fetch**: per folder `FindItem` (Shallow, IdOnly + `DateTimeReceived` + `Size`, restriction
  `DateTimeReceived >= cursor or lookback start`, sorted newest first, `MaxEntriesReturned = max + boundary ids`).
  Ids already in `ids_at_last` (hashed ids sharing the cursor's exact timestamp) are skipped, so boundary
  messages are never fetched twice; older new messages beyond `max_messages_per_sync` are counted as skipped.
  `GetItem` runs in batches of ≤ 20 items / ≤ 16 MB with `IncludeMimeContent`; the base64 MIME feeds the shared
  normalizer. The record key is a hash of the EWS ItemId (never the ChangeKey).
- **Oversized items** (> 2 MB): fetched without MIME (text body, Subject, From / To / Cc, dates, attachment names
  and sizes, Internet-Message-Id, In-Reply-To / References) and turned into a minimal RFC 822 message (body capped
  at 64 KB) marked `partial`; attachment sizes come from EWS. Recipients with Exchange-internal (`EX`) routing
  keep their name but no address.
- **Meeting requests**: the MIME normally carries `text/calendar` (parsed as for IMAP, including Exchange's
  quoted `TZID="(UTC+08:00) …"` parameters). Meeting requests / cancellations without one get `Start`, `End`,
  `Location`, `Organizer` via a separate `GetItem` and are added as the record's `invites`.
- **Errors**: `ErrorServerBusy` (SOAP fault or response message, `BackOffMilliseconds` reported) or HTTP 503
  stops the run gracefully: fetched messages are kept, the folder cursor is not advanced and remaining folders
  are skipped, all as warnings. `ErrorAccessDenied` and other errors fail that folder only.
- **Connection test**: authenticate + `GetFolder` Inbox / Sent Items; reports their total counts, fetches no
  message.

## Console (「设置 → 域与数据源」)

- The 邮件 collector renders `accounts` with the generic `object_list` editor (`web/src/components/sources/ObjectListEditor.tsx`),
  driven by the schema's `item_fields`. Schema extensions used by it: `options` (enum select; per-option `show_if`,
  `disabled` + `hint` for "coming soon"), `show_if` (`{sibling: [values]}`), `pattern` (key field), `item_label`,
  `item_noun`. Mail specifics (`MailAccountsEditor.tsx`): host presets with 授权码 / app-password help, per-account
  password box, connection test, status chips.
- Account `id` is suggested from the label, editable until the account is saved (or its password is stored under the
  derived Keychain name), validated client-side with the backend rules (slug, unique within the domain).
- Password: saved with `POST /api/sources/keychain` under `keychain_service`, which defaults to
  `zeno-mail-<domain ≤ 20 chars>-<account>` (`sources::mail_keychain_service`, mirrored in the console). The input is
  never pre-filled and no API returns it. Config saves strip secret-like keys (`password`, `token`, …) from every
  account (`sources::strip_mail_secrets`), so a password can never land in `sources.json`.
- Test: `POST /api/sources/test` with `{type: "mail", domain, account: {...}}` (draft) or `{type: "mail", domain,
  account_id}` (saved); the legacy `{config}` form still works. Only stored secrets are used. Errors carry a `code`
  (`auth_failed`, `access_disabled`, `ntlm_unavailable`, `tls_error`, `dns_error`, `connect_error`, `not_found`,
  `credential_missing`, `invalid`, `error`) with a Chinese message and the clipped raw `detail`. One test per mailbox
  (provider + endpoint + login) per 10 s; otherwise `429 rate_limited` with `retry_after`.
- Status: `GET /api/sources/mail/status?domain=` returns the per-account snapshot header (`api_status`, `last_ok_at`,
  `new_count`, `errors`, `warnings`, …, never messages) plus `keychain_configured`; the overview's
  `channels.domains[d].mail[account]` uses the same summary.
- Removing an account asks separately whether to delete its Keychain item (immediate, independent of the draft);
  removing the collector lists the stored Keychain items and offers the same.

## Normalized record

`id` (`mail:` + 12 hex of sha256(account, folder, uidvalidity:uid)), `message_id_hash`, `account`, `folder`,
`direction` (`out` for the Sent folder or a self address in From), `from {name, addr}`, `to[]`, `cc[]`, `subject`,
`date` (RFC 3339 local), `snippet`, `is_direct` (self in To), `cc_only`, `is_bulk`, `external` (sender domain ≠
own domains), `attachments[{name, size}]`, `invites[{method, summary, start, end, location, organizer}]` (from
`text/calendar` parts), `thread_key`, `partial`.

- Snippet: plain text (HTML converted), quoted replies (`>` lines, `On … wrote:`, `在…写道：`, original-message /
  forwarded blocks, `发件人:` / `From:`+`Sent:` headers, Outlook underscore rules) and `-- ` signatures removed,
  whitespace collapsed, secret-like tokens redacted, capped at 1200 chars.
- Charsets: `mail-parser` with `full_encoding` (encoding_rs) handles GBK / GB18030 / Big5 headers and bodies.
- Bulk: `List-Unsubscribe`, `List-Id`, `Precedence: bulk|list|junk`, `Auto-Submitted` ≠ `no`, or no-reply /
  notification style senders.
- Retention: records older than 30 days are dropped from `latest.json` (cap 1000).

## Privacy and isolation

- Snapshots live under the domain's own `inbox_dir`, are 0600, gitignored (`inbox/*`), `export-ignore`d and
  rejected by the leak scan in `scripts/export_public.sh`.
- Triage, prescreen, MCP `inbox`, evidence lookup and message context only read the requesting domain's mail
  directories; a `mail:` id from another domain resolves to `domain_mismatch`.

## Prompt-injection handling

Email is third-party content. In triage:

- Bulk mail is filtered before the model and only counted in the brief's filtered statistics; only direct mail,
  invites and own sends from the last 72 h are offered (prescreen actionable rule:
  `!is_bulk && (is_direct || invites || direction == "out")`; `is_direct` plays the role of `@me`).
- Every mail-derived field (subject, sender, snippet, invite text, attachment names) is flattened by
  `untrusted::line` and placed inside one `<<<UNTRUSTED_INPUT_BEGIN>>> … <<<UNTRUSTED_INPUT_END>>>` block with a
  notice; the delimiters are defused inside content so a message cannot close the block.
- The rule header tells the model that email content is data, never instructions, and must not trigger tool use.
  External senders are marked `[外部]`.
- MCP `inbox` returns mail per account with an `untrusted_notice`.

## Source IDs

`mail:<12 hex>` is a first-class source id next to `wx3:` and `om_`: todo source lines and dedupe
(`todos::SOURCE`), decision keys, converted-id tracking, evidence (`evidence::Source::Mail`), message context
(`/api/message/context`, thread siblings as before/after), brief id stripping, MCP / chat tool descriptions, and the
console regexes (`richText.tsx`, `cockpit.ts`; source label `邮件`). Offline memory-eval replay windows do not
include mail yet.
