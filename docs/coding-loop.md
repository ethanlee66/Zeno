# Checks and Plans for Code Work (optional)

[简体中文 design doc](design/coding-loop.md)

How a [session](task-sessions.md) that changes code is kept on track: it can write a plan first, it works in its own worktree, and it checks its work before it stops.

## What happens

1. **Plan first (optional)**: ask for a plan, or require one for a repository with `verify.require_design_first`. The session is told not to change files, but nothing blocks it: it has the same access as when it does the work. It then waits until you click **Approve and go ahead**. If code in one of its git worktrees changed while it was planning, a warning stays above the plan until you approve. `git push` stays locked until then.
2. **Separate worktree**: a dispatched session changes code on its own branch, never in your main checkout. Pushing, merging and sending stay locked until you ask for them in that session.
3. **Self-check**: before it stops, the session goes through the checklist and runs the repository's check commands. It fixes what fails, or says what it could not get to pass. Read the result and the changes yourself: this is the agent's own account, and Zeno does not run the checks a second time.

Zeno used to run its own checks after each session and could send a session back for rework. Those automatic runs are gone; the older settings for them (`enabled`, `mode`, `max_fix_rounds`, `budget_minutes`, `repos`, `reviewer`, …) no longer do anything and disappear from the file the next time you save these settings.

## Configuration

Per repository, `config/repos.json` → `verify` (see `config/repos.example.json`). It holds commands that run on this machine, so it is edited in the file only, never in the console:

| Key | Meaning |
| --- | --- |
| `require_design_first` | New sessions for this repository write a plan first |
| `gates` | The check commands the session runs, e.g. `[{ "name": "check", "cmd": ["./scripts/check.sh"] }]` |
| `allow_auto_detect` | Without `gates`: whether Zeno may suggest the usual commands it finds in the repository |

In `config/events.json` → `coding_loop`:

| Key | Meaning |
| --- | --- |
| `queue` | `max_running` (1–10, default 3) and `paused` for work that Ask Zeno hands out |
| `models_by_runner` | Default models per [runner](coding-runners.md) |
| `auto_draft_reply` | Save a reply draft when a session with a source message finishes, and with a new to-do whose answer is already known |
| `allow_auto_detect_gates` | Default for `allow_auto_detect` |
| `general.max_delivery_mb` | Size limit for the results kept of a session (1–1024) |

The queue, the default models and the reply drafts can be changed in **Settings → Runners**.

The history of this feature is in [design/coding-loop.md](design/coding-loop.md) (Chinese).
