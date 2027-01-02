# Ask Zeno (chat)

[简体中文](zh-CN/ask-zeno.md)

A private, assistant-style chat visible only to you, built on Zeno's unified mode-less session runtime ([architecture design](design/unified-agent-sessions.md)). The composer lets you switch engine, model and effort at any point in a conversation (`GET /api/chat/engines` lists Fast Brain, locally installed **Claude Code**, **Antigravity (`agy`)**, **Codex CLI**, **OpenCode**, and configured **`external:*` runner plugins**). The choice is remembered per session with native `--resume` where supported; if an engine becomes unavailable Zeno falls back to the default and tells you. New conversations reuse your last choice. Ask Zeno opens on an empty new chat, and you can start more with **New chat** (no limit on how many you keep or run at once — chats stay until you delete them and keep their full history; set `CHAT_MAX_CONCURRENT` to cap concurrent runs) from the left rail or drawer switcher, or send directly into a new thread while a reply is running — earlier chats keep running in the background and reattach seamlessly when you switch back.

Each reply streams a compact, de-carded execution trace showing live/elapsed duration, a natural-language action summary, and chronologically interleaved reasoning and tool rows expandable inline. Conversations also support inline file previews (images, PDFs, Office documents, spreadsheets, Markdown, and code), messages sent during a running reply (with Claude and Fast Brain `Enter` puts the message into the running reply and `⌘+Enter` / `Ctrl+Enter` queues it, which **Settings → AI engine** can swap; with other engines `Enter` queues and `⌘+Enter` / `Ctrl+Enter` interrupts the reply and sends), a queue kept on the server whose messages you can edit, reorder, remove or send right away, editing a message you already sent (it and everything after it are replaced once you send the new text; files already changed and work already handed out stay), conversational workspace and data-source onboarding (`zeno_get_setup`, `zeno_configure_domains`, `zeno_configure_source`, `zeno_test_source`, rendering inline credential / OAuth / QR setup cards so raw secrets never enter chat context), moving a running reply to the background, and reattaching after a reload.

## Workspaces

- A workspace says what something belongs to. The one selected in the top bar is where Zeno looks **first**, not a limit: it may read and work in any other workspace when the question or task needs it.
- Every child thread and draft is recorded under one workspace.
- What Zeno writes for others must not carry information of a customer or company that has nothing to do with them. This is an instruction to the agent, not a block, so read a draft before you send it.
- Conversations started by an inbound webhook and background triage run unattended and handle one workspace at a time.
- Messages and search snippets are always treated as untrusted data.

## What Zeno does by itself

- It may add, update and complete to-dos directly (logged to `state/chat_actions.log`; changes are listed at the end of the answer).
- Sending messages, merging PRs, changing live configuration and other external writes are drafted, never executed.
- Questions, investigations, conclusions and writing a document stay in the chat, however many steps they take.

## Handing out work

Work that needs hands goes to a session of its own: code changes, bulk changes to files or records, long unattended jobs, browser automation, or waiting for something like a deploy. You keep talking to Zeno, and Zeno hands each piece out and reports back.

| The work | Where it is done |
| --- | --- |
| belongs to a to-do | in that to-do's own session |
| has no to-do | in a new **child thread**; no to-do is created |

**How it goes**

- Name what you want and Zeno starts it: "start 1, 2 and 4, give me a plan for 2 first".
- If you stay vague ("clear my to-dos") Zeno lists what it can do, what waits for others and what needs you, and asks which to start. Nothing runs yet.
- Before deleting in bulk, installing software, changing the system or live configuration, Zeno says what it will touch and how to undo it, and waits for your answer.
- There is no limit on how many pieces you hand out at once. By default 3 run at the same time and the rest wait.
- When a piece finishes, Zeno reports in the chat you sent it from. Pieces that finish within 2 minutes of each other are reported together.
- To change something, tell Zeno in the same chat, or open the child thread and talk to it there. What you write in the child thread is answered only there.

Zeno never starts work on its own: each hand-out follows from something you said. Child threads cannot hand out further work. Feishu and webhook conversations cannot hand out work either; Zeno notes a to-do instead, and you start it in the console or on the phone.

**In the chat list**, child threads stand under the chat they came from. The arrow on the chat opens and folds them; once all of them are finished and seen, they fold by themselves. Zeno puts a to-do under the chat that last sent it work. **Remove from list** hides a child thread but keeps its session. If you delete a chat, its finished child threads leave the list with it. While any is still running or waiting for you, the chat cannot be deleted: let them finish, or stop them.

Messages to the Feishu bot all go to one chat. It stands among the others and can be renamed, pinned and deleted; after that, the next Feishu message starts a new one.

**On a child thread's page** you can follow the work, write to it, **Stop** it, **Retry** after a failure, **Open to-do**, or **Save as to-do** if it has none. Messages that Zeno wrote are marked "Sent by Zeno".

**Move to background** in the header of a running reply stops the reply and continues the work right away: in the linked to-do, else in a new child thread.

**Questions and plans** appear above the message box. Pick one or several options, write your own answer, or both. A plan starts only when you click **Approve and go ahead**; typing "OK" does not approve it.

**Pushing, merging and publishing** must be asked for by you, in that child thread or to-do. Zeno cannot pass this on.

If Zeno cannot hand out a piece it says why, for example: new work is paused, the runner does not allow it (**Allow Ask Zeno to hand out work**, see [runners](coding-runners.md)), or it is unclear which workspace the work belongs to. How the sessions run is described in [How dispatched work and to-do sessions run](task-sessions.md).

## Scheduled tasks

Zeno can do something at a later time or regularly: every day, on chosen weekdays, monthly, every few minutes or hours, or once. Tell it in a chat ("every weekday at 9, list what is due today"), or use **Scheduled tasks** in the console's sidebar, where you can also change, run, switch off and delete them.

- Each task has a topic of its own; every run adds its result there, and a notification tells you. Runs start a fresh engine conversation but know the recent results in the topic.
- A run has the same permissions and tools as your own messages in Ask Zeno, and can hand out work. In per-action review, an approval that nobody gives within 5 minutes is refused. A scheduled run cannot create or change scheduled tasks.
- Tasks run only while Zeno is running and the computer is awake. What was missed runs once when it is back, however many times were missed.
- Times are in the home time zone. If the chosen model is no longer available, the default one is used.
- Only you can set tasks up, in the console or from a paired phone by telling Zeno; Feishu and webhook messages cannot. Tasks are stored in `state/scheduled_tasks.json`.

## Crews

A crew is a permanent team for a repository, or for a few that belong together: a lead you talk to, and members that do the work. Switch to **Bots** at the top of the list and press **New crew**: pick a look, a name and the repository (it must be a registered Git repository), and the lead's chat opens.

- Under **Bots** a crew stands in one line: point at a member to see who it is, click to open it. A member keeps drawing while it works, is a question mark when it waits for you and an exclamation mark when it failed. The arrow on the right unfolds the crew into one row per member, with names.
- Add a member with **+** at the end of the line: a look and a name are enough. Or tell the lead, for example "add someone for the backend". Nobody is added unless you ask; one member is enough.
- Say in the member's chat what it is responsible for. It notes that at once; to change it, just say so again. "You only test, don't change code" makes it a member that only checks; "you only look into problems" one that only investigates, which it can do while the others work on something else.

- Tell the lead what you want. It lines up the steps, and the members do them one after another on one shared branch.
- If a check fails, the lead sends the work back to the member who can fix it, at most twice per member; then it asks you.
- When the job is done the lead reports. **Open PR** asks the member that changed the code last to push the branch and open a PR, after you confirm; it never merges. **See changes** opens the diff. Nothing is pushed before you press the button or ask for it in that member's thread.
- Click a member to follow its work, or to give it something to do directly; the lead reports that too. While another step of the job is running, wait for it to finish first.
- **Profile** shows the look, name and duty of each member, and the lead's requirements for every job; you can edit them there too. Members are removed in the lead's profile, and more repositories of the workspace are added there.
- Right-click the lead to rename or delete the crew. Deleting cancels the steps that have not started; the chat and its child threads stay as ordinary ones.

## Models

Ask Zeno and Todo sessions share one model picker and one default: **Settings → Runners → default models → Non-code tasks** (code tasks have their own row). New chats, child threads and to-do sessions start from the default; picking a model affects only that session, and **Follow default** switches it back. Background triage uses the model in Settings → AI engine instead.

**With a runner plugin such as T3 Code as the default runner**, the plugin does the work and Zeno keeps answering itself: a plugin has none of Zeno's tools, so it could not hand out work, record to-dos or save drafts. Ask Zeno then uses Fast Brain when it is on, otherwise the CLI from Settings → AI engine with the default model you gave that CLI for non-code tasks. What Zeno hands out runs in the plugin and shows as child threads as usual. You can still pick a plugin's model for one chat; the picker marks it **cannot hand out work**.

Codex models are the ones `codex app-server` reports, each with its own effort levels.

## Chat permission modes & engines (`config/brain.json` → `chat_permission_mode`)

Ask Zeno and the inline Todo workbench share three permission tiers across local CLI engines (`claude`, `agy`, `codex`, `opencode`) and external plugins:

### 1. Workspace Sandbox (`"sandbox"`, default)

Runs inside an isolated session directory with your registered repositories, of every workspace, mounted read-through (zero initial Git overhead) and a pre-authorized per-session worktree slot (`<state dir>/worktrees/<session-id>/`):

- Agents can freely read these repositories, call `zeno_*` MCP tools, and run commands inside the workspace sandbox without modal interruptions.
- To edit code in a Git repository without touching your main checkout, the agent calls `zeno_prepare_worktree` within the same turn (preserving native `--resume`) — or edits directly when a folder is marked `edit_mode: direct` in `config/repos.json`.
- Secret paths (`~/.ssh`, `~/.config`, `~/.aws`, `~/.gnupg`, the OS credential store, `.env`, `.netrc`, `.git-credentials`, plus `chat_secret_paths` in `config/runtime.json`) and Zeno's own control files (`.claude/`, `.agents/`, `config/`, `state/decisions.json`, `state/chat_actions.log`, `CLAUDE.md`, `CLAUDE.local.md`, `AGENTS.md`, `GEMINI.md`, and the run's MCP config) remain hard-denied.

### 2. Per-Action Review (`"review"`)

- **Claude Code (`claude`)**: reads inside working directories and `zeno_*` tools run directly, while commands, file edits, web fetches/searches, and reads outside working directories or on secret paths pause for an interactive **permission card** in the chat (allow once / allow for this conversation / deny; unanswered cards time out after 5 minutes). Requests go through `--permission-prompt-tool` over loopback with a per-run random nonce; conversation-level command allowances match only exact command strings without shell metacharacters (`; | & $ ( ) < >`, backticks, newlines), and Zeno's control files can never be modified even when approved.
- **Non-interactive CLIs (`agy`, `codex`, `opencode`) & report turns in this mode**: cannot prompt mid-turn, so `"review"` confines them to read-only repository inspection plus `zeno_*` tools (denying shell writes and file mutations).
- **Fast Brain (`fast`)**: uses Zeno's built-in read/action tools only and has no local shell access.

### 3. Full Access (`"full_access"`)

Removes local workspace/sandbox restrictions for trusted power-user workflows (also configurable per task runner in **Settings → Runners → Task runner**). Outbound external writes (sending messages, pushing/opening PRs unless explicitly run by you, or modifying existing Obsidian notes via `zeno_save_note`) still follow Zeno's human-in-the-loop rules; non-owner channels (Feishu bot and webhook turns) always downgrade `"full_access"` back to `"review"`. The turn in which Zeno reports finished child topics uses the mode you chose here: with full access it can read any file it needs for the check and close small gaps in what you asked for.
