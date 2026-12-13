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
      "codex": { "bin": "codex", "sandbox": "workspace-write" },
      "opencode": { "bin": "opencode" },
      "agy": { "bin": "agy", "sandbox": true }
    },
    "external": {
      "my-agent": {
        "label": "My Custom Agent",
        "command": "/usr/local/bin/my-zeno-runner",
        "args": [],
        "env": {}
      }
    }
  }
}
```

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
