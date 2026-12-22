# Ask Zeno (chat)

[简体中文](zh-CN/ask-zeno.md)

A private, assistant-style chat visible only to you, built on Zeno's unified mode-less session runtime ([architecture design](design/unified-agent-sessions.md)). The composer lets you switch engine, model and effort at any point in a conversation (`GET /api/chat/engines` lists Fast Brain, locally installed **Claude Code**, **Antigravity (`agy`)**, **Codex CLI**, **OpenCode**, and configured **`external:*` runner plugins**). The choice is remembered per session with native `--resume` where supported; if an engine becomes unavailable Zeno falls back to the default and tells you. New conversations reuse your last choice. Alongside the permanent **Ask Zeno** main session, you can open new **Threads** (no limit on how many you keep or run at once — threads stay until you delete them and keep their full history; set `CHAT_MAX_CONCURRENT` to cap concurrent runs) from the left rail or drawer switcher, or send directly into a new thread while a reply is running — earlier chats keep running in the background and reattach seamlessly when you switch back.

Each reply streams a compact, de-carded execution trace showing live/elapsed duration, a natural-language action summary, and chronologically interleaved reasoning and tool rows expandable inline. Conversations also support inline file previews (images, PDFs, Office documents, spreadsheets, Markdown, and code), persistent server-side FIFO queuing (`Enter` queues follow-up messages while a turn is running; `⌘+Enter` / `Ctrl+Enter` interrupts the active turn and sends immediately, or steers live when supported), conversational domain and data-source onboarding (`zeno_get_setup`, `zeno_configure_domains`, `zeno_configure_source`, `zeno_test_source`, rendering inline credential / OAuth / QR setup cards so raw secrets never enter chat context), handing off any running reply to a task session, and reattaching after a reload.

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

## Models

Ask Zeno and Todo sessions share one model picker and one default: **Settings → Task sessions → default models → non-code tasks** (code tasks have their own row). New topics and new todo sessions start from the default; picking a model affects only that session, and **Follow default** switches it back. Background triage uses the model in Settings → AI engine instead. Codex models are the ones `codex app-server` reports, each with its own effort levels.

## Chat permission modes & engines (`config/brain.json` → `chat_permission_mode`)

Ask Zeno and the inline Todo workbench share three permission tiers across local CLI engines (`claude`, `agy`, `codex`, `opencode`) and external plugins:

### 1. Workspace Sandbox (`"sandbox"`, default)

Runs inside an isolated session directory with scoped domain repositories mounted read-through (zero initial Git overhead) and a pre-authorized per-session worktree slot (`<state dir>/worktrees/<session-id>/`):

- Agents can freely read scoped repositories, call `zeno_*` MCP tools, and run commands inside the workspace sandbox without modal interruptions.
- To edit code in a Git repository without touching your main checkout, the agent calls `zeno_prepare_worktree` within the same turn (preserving native `--resume`) — or edits directly when a folder is marked `edit_mode: direct` in `config/repos.json`.
- Secret paths (`~/.ssh`, `~/.config`, `~/.aws`, `~/.gnupg`, the OS credential store, `.env`, `.netrc`, `.git-credentials`, plus `chat_secret_paths` in `config/runtime.json`) and Zeno's own control files (`.claude/`, `.agents/`, `config/`, `state/decisions.json`, `state/chat_actions.log`, `CLAUDE.md`, `CLAUDE.local.md`, `AGENTS.md`, `GEMINI.md`, and the run's MCP config) remain hard-denied.

### 2. Per-Action Review (`"review"`)

- **Claude Code (`claude`)**: reads inside working directories and `zeno_*` tools run directly, while commands, file edits, web fetches/searches, and reads outside working directories or on secret paths pause for an interactive **permission card** in the chat (allow once / allow for this conversation / deny; unanswered cards time out after 5 minutes). Requests go through `--permission-prompt-tool` over loopback with a per-run random nonce; conversation-level command allowances match only exact command strings without shell metacharacters (`; | & $ ( ) < >`, backticks, newlines), and Zeno's control files can never be modified even when approved.
- **Non-interactive CLIs (`agy`, `codex`, `opencode`) & `subagents` follow-up turns**: cannot prompt mid-turn, so `"review"` confines them to read-only repository inspection plus `zeno_*` tools (denying shell writes and file mutations).
- **Fast Brain (`fast`)**: uses Zeno's built-in read/action tools only and has no local shell access.

### 3. Full Access (`"full_access"`)

Removes local workspace/sandbox restrictions for trusted power-user workflows (also configurable per task runner in **Settings → Task sessions → Task session runner**). Outbound external writes (sending messages, pushing/opening PRs unless explicitly run by you, or modifying existing Obsidian notes via `zeno_save_note`) still follow Zeno's human-in-the-loop rules; non-owner channels (Feishu bot and webhook turns) always downgrade `"full_access"` back to `"review"`.
