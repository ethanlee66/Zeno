# Pluggable Coding & Task Runners

[简体中文](zh-CN/coding-runners.md) · [Architecture design](design/coding-runners.md)

Zeno decouples task-session orchestration (approval cards, git worktrees, design-first review, verification loop, rework, deliverables) from the underlying coding agent CLI. You can switch between built-in CLI runners or plug in any custom coding agent via the `zeno-runner-v1` external plugin protocol.

## Built-in Runners

Configure the active runner in *Settings → Task sessions → Task session runner* or in `config/runtime.json` (`task_runner.active`):

| Runner ID | CLI | Execution Mode & Safety | Follow-up / Resume |
| --- | --- | --- | --- |
| `codex` (default) | `codex` | `codex exec --cd <cwd> --sandbox workspace-write --json` (read-only `--sandbox read-only` in design-first mode) | `codex exec resume <thread_id>` |
| `opencode` | `opencode` | `opencode run --format json --dir <cwd>` | `opencode run --session <session_id>` |
| `agy` | `agy` | Official documented flags only: `agy -p --output-format stream-json --mode <plan\|agent> --settings <session-scoped-file>`. Never uses undocumented flags or mutates `~/.gemini/antigravity-cli/settings.json`. | `agy --resume <session_id> -p` |
| `external:<name>` | Any executable | Out-of-process JSON CLI plugin implementing `zeno-runner-v1` | Declared via `manifest` capabilities |

For built-in CLI runners (`codex`, `opencode`, `agy`), Zeno itself manages isolated Git worktrees under `<ZENO_STATE_DIR>/worktrees/<repo-slug>/<session-id>/` and runs each session in a supervised background worker (`zeno-event-router --mode runner-worker`).

## Configuration (`config/runtime.json`)

```json
{
  "task_runner": {
    "active": "codex",
    "timeout_secs": 1800,
    "runners": {
      "codex": { "binary": "codex", "sandbox": "workspace-write" },
      "opencode": { "binary": "opencode" },
      "agy": { "binary": "agy", "sandbox": true }
    },
    "external": {
      "my-agent": {
        "label": "My Custom Agent",
        "command": "/usr/local/bin/my-zeno-runner",
        "args": [],
        "env": {},
        "allow_spawn": false
      }
    }
  }
}
```

**Ask Zeno sub-agents** ([design](design/chat-subagents.md)): Ask Zeno may start task sessions on the active runner without your approval only when that runner allows it. `allow_spawn` defaults to `true` for `agy` and for `codex` (codex only while its `sandbox` is `workspace-write` or `read-only`; `danger-full-access` never allows it), and to `false` for `opencode` and every external plugin, whose sandbox Zeno cannot see — switch it per runner in the runner settings, or set `task_runner.runners.<id>.allow_spawn` / `task_runner.external.<name>.allow_spawn`.

**Default models per runner** ([design](design/task-sessions.md) §16.4): provider ids differ between runners (the T3 plugin lists `antigravity`, the built-in `agy` lists `agy`), so each runner keeps its own task-session default models (global default, code tasks, non-code tasks) in `config/events.json` → `coding_loop.models_by_runner.<runner id>`, edited in *Settings → Task sessions → Default models* for the active runner and validated against that runner's model list. A runner with an entry uses only that entry; a runner without one falls back to the older shared `coding_loop.models` block. When you switch runners, the console suggests carrying the previous runner's defaults over — nothing changes until you apply and save. Cards that were already drafted keep the provider / model they stored: after a switch, a pending card drafted under another runner may name a provider the new runner lacks — change the model on the card before approving.

## Writing an External Runner Plugin (`zeno-runner-v1`)

Any executable or script can act as a runner by implementing these subcommands (JSON on `stdin`/`stdout`, diagnostics on `stderr`, exit `0` on success):

1. `<cmd> manifest` → returns JSON capabilities:
   ```json
   {
     "protocol": "zeno-runner-v1",
     "id": "external:my-agent",
     "label": "My Custom Agent",
     "manages_worktree": false,
     "supports_followup": true,
     "supports_design_mode": false,
     "supports_model_catalog": false,
     "supports_open_external": false
   }
   ```
2. `<cmd> start` ← reads `StartSessionRequest` JSON on `stdin`, returns `StartSessionResult` JSON (`{ "session_id", "worktree_path?", "branch?", "link?", "provider?", "model?" }`).
3. `<cmd> status <session_id> [--messages <N>]` → returns `SessionSnapshot` JSON (`{ "state": "running|idle|completed|failed|cancelled", "updated_at?", "messages": [{ "role", "text" }], "link?", "provider?", "model?", "branch?", "worktree_path?" }`).
4. `<cmd> send <session_id>` *(optional, when `supports_followup: true`)* ← reads `{ "message", "mode?" }` JSON on `stdin`.
5. `<cmd> models` *(optional, when `supports_model_catalog: true`)* → returns `{ "default?", "providers": [...] }`.
6. `<cmd> open` *(optional, when `supports_open_external: true`)* ← reads `{ "session_id", "workspace_path" }` JSON on `stdin`.

See [docs/design/coding-runners.md](design/coding-runners.md) for the complete schema reference.
