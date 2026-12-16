# Ask Zeno (chat)

[简体中文](zh-CN/ask-zeno.md)

A private, assistant-style chat visible only to you. The composer lets you switch engine, model and effort for the conversation (`GET /api/chat/engines` lists Fast Brain and the locally installed Claude Code and Antigravity). The choice is remembered per session; if it becomes unavailable Zeno falls back to the default and tells you. New conversations reuse your last choice. Alongside the permanent **Ask Zeno** main session, you can open new **Threads** (no limit on how many you keep or run at once — threads stay until you delete them and keep their full history; set `CHAT_MAX_CONCURRENT` to cap concurrent runs) from the left rail or drawer switcher, or send directly into a new thread while a reply is running — earlier chats keep running in the background and reattach seamlessly when you switch back. Conversations also support document and image attachments, steering a running turn, a server-side queue of follow-up messages, handing off any running reply to a task session, and reattaching to a running turn after a reload.

## Read across domains, write within one

- The domain selected in the top bar is a **focus**, not a lock: answers may consult any domain and search in several steps (focused domain first).
- Outbound artifacts — task session cards, a draft message to a group or person — may only use information from the **target domain**.
- Messages and search snippets are always treated as untrusted data.

## Local actions are automatic, external writes need approval

- The chat may add / update / complete todos directly (logged to `state/chat_actions.log`; changes are listed at the end of the answer).
- Sending messages, merging PRs, changing live config and other external writes are drafted, never executed.
- Task session cards default to *pending approval*; only when your message in the current turn explicitly asks to start now ("just fix it", "start now") is at most one card per turn started automatically.
- What goes to a task session: code changes; bulk or irreversible operations that change your machine or an external system (bulk file deletes, upgrades, system settings, bulk record edits); long unattended jobs; working through a large batch item by item; browser automation; work that waits for an external event (CI, a deploy, a file). Q&A, investigations, conclusions and writing a document or plan stay in the chat however many steps they take — an investigation that ends in cleanup gives its conclusion here and proposes the cleanup as a card. You can still hand any running reply off yourself with the button in its header.
- **Sub-agents**: for that work Ask Zeno by default starts task sessions itself (`zeno_spawn_agent`) — no approval card, several in parallel when the work splits, at most 5 per message, sharing the full-auto `max_running` slots. The reply lists them with live status — click one to open its card; a sub-agent still waiting in the queue can be stopped there (one already running cannot be stopped from the chat yet); when all sub-agents of a message have finished, Ask Zeno runs a follow-up turn in the same chat that checks each delivery against its acceptance list and reports back (this follow-up cannot start new sub-agents; a redo is drafted as a card). Ask Zeno drafts a card instead when you ask for a plan first, when the change is large or unclear, or when a sub-agent cannot start (the runner does not allow it — see `allow_spawn` in [coding-runners.md](coding-runners.md) — full-auto is paused, the domain is ambiguous in the All view, or a limit is reached). Sub-agents still never push, merge, send or change production settings on their own: those stay drafts for you to approve. Feishu and webhook turns never start sub-agents.

## Claude Code runner: full capability, per-action approval

The run starts at the repository root, with each domain's code repositories as additional working directories and an unbound `zeno-mcp` mounted.

- Reads inside the working directories and `zeno_*` tools run directly.
- Running commands, editing files, fetching web pages, web search, and reading outside the working directories or secret-like paths (`~/.ssh`, `~/.config`, `~/.aws`, `~/.gnupg`, the Keychain, `.env`, `.netrc`, `.git-credentials`; extend with `chat_secret_paths` in `config/runtime.json`) show a **permission card** in the chat: allow once / allow for this conversation / deny. Cards not answered within 5 minutes are denied.

Approval rules:

- Requests go through `--permission-prompt-tool` to a loopback endpoint, authenticated by a per-run random nonce written only into the private MCP config of that run.
- Conversation-level allowances live in memory only (cleared on restart). Commands match only on the exact full string; commands containing `; | & $ ( ) < >`, backticks or newlines always ask. File edits are limited to the working directories. Web access is allowed per domain name. Secret paths always ask, every time.
- Zeno's own control files (`.claude/`, `.agents/`, `config/`, `state/decisions.json`, `state/chat_actions.log`, `CLAUDE.md`, `CLAUDE.local.md`, `AGENTS.md`, `GEMINI.md`, the run's MCP config) can never be modified, even when approved.
- Only project-level settings are loaded, so global allow rules cannot bypass approval.
- Non-streaming requests and Fast Brain cannot ask for approval; such operations are always denied.

## Antigravity runner

agy cannot ask mid-run. It may read the repository and the domains' code repositories and call Zeno tools. Because agy merges "always allow" commands from the user's global settings into every run, chat **denies all commands** (`command(*)`; deny rules take precedence over any global allow); file writes, network access and secret reads are denied too. Switch to the Claude runner when you need commands with per-action approval.

## Other CLIs

Codex, OpenCode and custom CLIs cannot ask per action or reliably confine shell and file reads, so they are not offered for chat (background triage is unaffected).
