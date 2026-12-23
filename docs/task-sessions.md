# Task Session Cards & Auto-Drafting (optional)

[简体中文](zh-CN/task-sessions.md)

When background triage meets a clear bug / change request, or an actionable work item (investigation, analysis, writing, data cleanup, code fixes…), it can draft a **pending-approval** task session card. A coding or general task session starts only after you approve it (unless full-auto mode is enabled for that domain).

## Flow

Single-domain triage → `zeno_add_todo` writes the todo → `zeno_propose_task_session` drafts a `pending_approval` card → desktop notification + console *Today → Task sessions awaiting approval* → you review / adjust and approve → the configured [task runner](coding-runners.md) starts a new session in the target workspace (Git repositories use a separate worktree by default; the todo moves to *In progress*).

Cards can also be created from Ask Zeno or the console.

When `DELIVERY.md` has a "Reply draft" section and the task is linked to a to-do and a source message, it is saved as a reply draft, never sent. Turn this off under **Settings → Task sessions → Draft a reply when a task finishes**.

## Prerequisites

- At least one configured [task runner](coding-runners.md) (`codex`, `opencode`, `agy`, or an `external:<name>` `zeno-runner-v1` plugin) configured in `config/runtime.json` (`task_runner`) or *Settings → Task sessions*.
- `config/brain.json` uses `local_cli` with `permission_mode: "triage_safe"`.
- No repositories need to be preconfigured per domain.

## Configuration (`config/events.json` → `auto_session_proposals`)

| Key | Meaning |
| --- | --- |
| `enabled` | Master switch (template default `false`) |
| `domains` | `["*"]`, empty or missing = automatic mode, every domain enabled; a list of domain ids enables only those. Never applies to `all`. |
| `exclude_domains` | Excluded in both modes |
| `notify` | Desktop notification, default `true` |
| `expire_days` | Days before an unapproved card expires, default 7 |

## Safety model

- The drafting tool is available only inside a background single-domain triage run: that run's `zeno-mcp` is bound to the run's domain by the backend (via launch arguments for runners with their own MCP config, or a 0600 binding file in the user state directory plus a random run token placed only in that triage prompt for runners sharing a workspace MCP config). Unbound, mismatched-domain or non-`triage_safe` calls are refused; interactive sessions and HTTP MCP cannot use it.
- **The target repository is not restricted to the domain.** A card may point at any repository or directory on the machine, including repositories registered under other domains. A repository name is matched first against the domain's registered repositories, then other domains' (`config/repos.json` or the collectors' local git roots); an absolute path of an existing directory also works. Without a target, Zeno matches keywords against the domain's repositories → other domains' repositories → the domain's first repository, and finally falls back to a per-card session folder `<state dir>/session-workspaces/<domain id>/<card id>/` (`~/Library/Application Support/Zeno` on macOS, `~/.local/state/zeno` on Linux, override with `ZENO_STATE_DIR`). It lives outside the Zeno repository so the session cannot read Zeno's own data, and is not a Git directory (no worktree) — suitable for research or docs tasks. The approval card's workspace picker lists the session folder, the domain's repositories first, then other domains' (labelled), plus *Custom path…*.
- De-duplicated by todo ID and source message ID (including cancelled / expired cards), with no daily cap. A fixed runaway guard (not configurable) stops auto-drafting for a domain for the rest of the day once it has auto-drafted 20 cards that day (code and non-code combined) and notifies you once.
- The task prompt is generated from a fixed template: the todo title, AI summary and original messages are placed inside an *untrusted input* block as problem description only. Steps are investigation-first: read code / config / local logs and reproduce, write a report (symptom, root cause or most likely cause, impact), and only fix on the worktree branch (with tests) when the root cause is clearly in this repository. Hard rules forbid push / merge / deploy / sending any message and touching files outside the repository; the session stops and reports when done.
- **Your approval is the gate** — including the choice of target workspace, branch, runner, and model. Review workspace, branch, and prompt before approving.

See also [Pluggable Coding & Task Runners](coding-runners.md) and the verification-first [coding loop](coding-loop.md).
