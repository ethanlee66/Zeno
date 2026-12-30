# Slack source

> **Summary:** Read-only Slack collection with the owner's own user token from an internal app the owner creates — private messages, mentions, threads the owner takes part in and watched channels — stored in a row shape shared by future chat sources.

Status: v1. Not in v1: downloading files, sending, realtime events (Socket Mode), Enterprise Grid org-wide tokens.

## 1. Access

- Each user creates an app in their **own** Slack workspace from a prefilled manifest (`setup_url` in
  `backend/assets/collector-schema.json`): user scopes only, no bot, no token rotation. Install it, copy the **User OAuth
  Token** (`xoxp-…`). Internal customer-built apps keep Slack's normal rate limits (Tier 3, 50+/min for
  `conversations.history` / `.replies`); one shared, unlisted Zeno app would get 1 request/min and 15 messages.
- Scopes: `channels|groups|im|mpim:read`, `channels|groups|im|mpim:history`, `users:read`, `search:read`. The constant in
  `sync/slack` and the manifest are compared by a test. All are read scopes; the client only knows read methods.
- The token lives in the system credential store (or an env var). It is never logged, echoed or stored elsewhere.
- One connection = one Slack workspace; several connections per Zeno workspace are allowed.
- Never use `assistant.search.context` (Real-Time Search API): its terms forbid storing results.

## 2. Shared chat rows (`backend/src/base/chat_rows.rs`)

Sources listed in `chat_rows::KINDS` write rows in one shape to `<out_rel>/<arrival day>.jsonl`; every reader (triage, guards,
tick, search, evidence, context, MCP, chat, drafts) goes through that module and never names `slack`. The module header
defines the row. `source_tag == "context"` rows exist only to make a neighbour understandable: they are shown in message
context and search but never triaged.

Message id: `<kind>:…-<Unix second sent>-<digits>`; readers use the second to open only the day files a message can be in. For Slack
`slack:<team>-<channel>-<ts with "." → "-">`, e.g. `slack:T01-C02-1766712345-123456` (Slack's `ts` is unique per
channel only). Only `[A-Za-z0-9_-]` after the colon. Case matters.

Windows ("the last 24 h") go by `received_at`, not by the message's own time: what is collected after a weekend with the computer
off still reaches triage. `chat_name` carries no `#`, which a to-do title would turn into a tag.

## 3. What is stored

| conversation | stored | tag |
|---|---|---|
| 1:1 private message | everything | `p2p` (`at_me` when it names the owner) |
| group private message | everything | `at_me`, else `watch` |
| channel in `watch_channels` | everything | `at_me`, else `watch` |
| any other channel | messages naming the owner (`<@U…>`; not `@here` / `@channel`) | `at_me` |
| | messages written by the owner | `own` |
| | up to 5 human messages directly before one of those | `context` |
| thread the owner started, wrote in or was named in | its new replies; the parent and up to 20 earlier replies as `context` when first seen | `at_me`, else `thread` |

`exclude_channels` (channel name with or without `#`, person's name, or id; case-insensitive) wins over everything: nothing of
it is stored, including through search hits. Join / leave / topic and similar service messages are dropped. `direction` is `out`
only when the sender id equals the token's user id.

## 4. How new messages are found

Slack has no "which channels changed" call, so each sync (every 2 min, like Feishu) does, within a budget of 30 history + 15 reply
+ 50 `users.info` calls and 25 s:

1. `auth.test`: team, own user id, granted scopes (`x-oauth-scopes`). Another team or user than the stored state → fresh state.
2. `users.conversations` every 10 min; a failed refresh keeps the old list.
3. **Search as a hint** (`search.messages`, newest first, for `<@me>`, `from:<@me>`, `to:me`): marks channels and threads to read now.
   Search may miss, lag or be refused; then only step 4's rotation finds the message. Its texts are never stored.
4. `conversations.history`: hinted conversations, then active private messages and watched channels, then the others, longest
   unchecked first. With a message in the last hour a conversation is read at every sync, else after 10 minutes; one silent for 3
   days, or of which only mentions count, after 30 minutes as long as search works (10 without it). Each conversation has its own
   cursor, advanced only after a complete read. Reads go back 24 h so parents with a newer `latest_reply` reveal thread activity
   without extra calls.
5. `conversations.replies` for threads with news, then tracked threads (3 days, ≤ 200) by the same hour / 10 minutes rule.
6. Names: from 10 unknown people on, the member list (`users.list`, 10 pages of 200, at most once a day), then `users.info` for the
   rest. Rows are never rewritten, so a conversation with people still unknown is put back as it was and read again at the next
   sync; the one with the fewest unknown people is asked for first. An id stands in only where Slack refuses to name someone.

Backlog: a conversation's cursor starts `lookback_hours_initial` (1–168, default 24) back and never reaches further than 7 days.
At most 5 pages of 200 per conversation and sync; what is older than that is skipped and reported as a warning.
HTTP 429 stops that method until `Retry-After` has passed; everything else goes on and nothing is lost.

State: `state/slack/<connection>.json` (0600): cursors, conversation list, names, tracked threads; written after the rows. `<out_rel>/latest.json`
holds only status (`team`, `user`, `api_status`, `errors`, `warnings`, `synced_at`).

## 5. Failures

`invalid_auth`, `not_authed`, `token_revoked`, `token_expired`, `account_inactive` → `api_status: auth_failed`, `error_kind: auth`. A missing
history / read scope is the same (the app has to be reinstalled); a missing `search:read` is a warning. A bot token (`xoxb-`) is refused
with a hint. No HTTP response → `error_kind: network`. A single unreadable conversation never fails the sync.

## 6. Adding another chat source

`chat_rows::KINDS` gives a kind to every reader, the to-do id pattern, the search and draft channels and the sync loop. Still by hand:

- backend: `sources.rs` (`TYPES`, labels, `MULTI_INSTANCE`, `SYNC_KEYWORDS`, credential names), `assets/collector-schema.json`, the
  collector's arm in `sync/mod.rs`, its connection test in `sources_api.rs`, its guide in `setup_tools.rs`;
- prompts, templates and MCP descriptions that list message id prefixes or source kinds as text;
- web and phone: icon, labels, the id patterns in `messageIds.ts`, `richText.tsx`, `todoText.ts` and `todos.ts`, the setup guide.
