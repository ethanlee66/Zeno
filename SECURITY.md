# Security policy

Zeno runs on your own machine and processes private chats, mail and code. This page summarizes the threat model and how to report a vulnerability.

## Threat model summary

**Assets**: message snapshots (`inbox/`), todos, memory, runtime state (`state/`), credentials for collectors and AI engines, and the local repositories Zeno can point agents at.

**Main threats**: prompt injection through collected messages, mail, logs or code comments; an AI engine or agent acting outside its domain or without approval; credential leakage into logs, todos or prompts; remote access to the local console.

**Defenses**

- **Read-only collectors** — Feishu, GitLab, GitHub, CNB, DingTalk, Slack and mail collectors only read. WeChat messages arrive only as files you drop into `inbox/wechat/queue/`; Zeno never reads, injects into or modifies a messaging client. Mail is never sent, moved, flagged or marked read.
- **Approval gate (human in the loop)** — every external write (sending messages, creating / merging PRs, changing live configuration, sending mail, deleting data) is only drafted and listed for your decision. Starting work on an item authorizes local / read-only preparation only; the external action needs your own explicit words in that session.
- **Domain isolation** — each domain has its own inbox, todo file and collectors. MCP tools require exactly one domain and refuse cross-domain or domain-less requests; background triage runs bind `zeno-mcp` to the run's domain. Outbound drafts may only use the target domain's information.
- **Untrusted input** — messages, search snippets, logs and diffs are wrapped as untrusted data in prompts and are never treated as instructions.
- **Secrets** — tokens live in the macOS Keychain or environment variables; config files hold only the service / variable name. Known secret patterns are redacted before memory entries, verification logs and delivery packs are written. Ask Zeno always asks before reading secret-like paths (`~/.ssh`, `~/.aws`, `.env`, …).
- **Agents with write access run only after explicit approval** — New messages only become to-dos; nothing starts by itself. Work starts when you send a message in a to-do session, or when you tell Ask Zeno in the console or the phone app to start it: Zeno then hands each piece to its own session and passes your request on. What Zeno passes on is marked as not your own words and never authorizes pushing, merging, publishing or sending; say that yourself in the session. Bulk deletion, software installation and system or live configuration changes are asked about first; this question is part of the agent's instructions, not a technical barrier. A plan is approved only with the button, for exactly the plan shown. Feishu, webhook and result-report turns cannot start work, and you can switch off handing out work per runner (**Settings → Runners**). Code sessions work on a local worktree branch and their prompt forbids pushing, merging, deploying or sending messages; built-in CLI runners use their documented sandbox/mode flags (e.g. Codex `--sandbox workspace-write` / `read-only`, AGY session-scoped `--settings` & `--mode`), while external plugins follow their own runner boundaries. Coding-loop rework is automatic only for repositories you mark `verify.mode: "active"`, and is bounded by circuit breakers. The coding-loop reviewer is read-only.
- **Ask Zeno** — with Claude Code, commands, file edits, web access and out-of-workspace reads each require a permission card; Zeno's own control files can never be modified. Antigravity chat denies all commands. CLIs that cannot be confined are not offered for chat.
- **Local console** — `zeno-server` binds to `127.0.0.1` by default and rejects requests carrying tunnel / reverse-proxy forwarding headers. It has no login: don't expose it to a network, and never point a tunnel at the console port.
- **Remote access (off by default)** — a separate listener on `127.0.0.1` (default port 3723) for paired devices, meant to be reached only through a private network that provides HTTPS, such as Tailscale Serve. It accepts only the host names you list, refuses browser origins and requests marked as coming from Tailscale Funnel or Cloudflare, and answers `404` to every route that is not on a fixed allowlist; settings, credentials, plugins, logs and MCP are not on it. Management actions live strictly on the local console port (`127.0.0.1:3721`) and are unreachable on the remote listener (`404`): when explicitly clicked by the owner, the console may run the fixed command `tailscale serve --bg <port>` (never accepting arbitrary arguments, never enabling Funnel, and never returning raw CLI account output — only allowlisted `https://login.tailscale.com/` Serve/HTTPS activation links when Tailscale reports Serve is disabled) and run an anti-SSRF HTTPS precheck strictly against the validated `allowed_hosts[0]` with redirects and proxies disabled. **Direct connections in the same Wi-Fi (separately off by default)** use a TLS listener of their own on all interfaces (default port 3724) with the same device tokens, scopes, route allowlist and audit log. It accepts private IPv4 addresses only, requires the `Host` the phone actually reached, and refuses browser origins and anything a proxy forwarded. Phones trust exactly the key named in the pairing code; it is stored owner-only in `state/remote/lan-key.pem` and changes only when you reset the certificate. A device pairs with a one-time secret (10 minutes) and gets its own token, stored only as a SHA-256 hash, with the scopes `read`, `operate` and `approve`; it expires after 30 idle days and revoking it also ends its open streams. Approving a plan must name the exact version that was shown. **`operate` is not a low-risk scope**: a message in a to-do session starts an agent, and a chat can hand out several pieces of work at once. Treat a paired phone like the computer itself, and revoke it if it is lost.

**Known limitations**

- Fast Brain sends prompts to the HTTP API you configure; the one-shot fallback (which includes private memory) is off by default.
- A local user or process with access to your account can read Zeno's files; Zeno does not encrypt data at rest.

## Supported versions

Only the latest `main` is supported; fixes are not backported.

## Reporting a vulnerability

Please report vulnerabilities **privately** through GitHub: open the repository's **Security** tab → **Report a vulnerability** (GitHub private vulnerability reporting / security advisory). Do not open a public issue or PR for security problems.

Include the affected version or commit, your platform, reproduction steps or a proof of concept, and the impact you observed. Please use synthetic data — never attach real messages, tokens or personal data. We aim to acknowledge reports within 7 days and will coordinate a fix and disclosure timeline with you.
