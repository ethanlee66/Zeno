# Pluggable Coding & Task Runners

[简体中文](zh-CN/coding-runners.md) · [Architecture design](design/coding-runners.md)

Zeno decouples task-session orchestration (approval cards, git worktrees, design-first review, verification loop, rework, deliverables) from the underlying coding agent CLI. You can switch between built-in CLI runners or plug in any custom coding agent via the `zeno-runner-v1` external plugin protocol.

## Built-in Runners

Configure the active runner in *Settings → Task sessions → Task session runner* or in `config/runtime.json` (`task_runner.active`):

| Runner ID | CLI / Engine | Execution Mode & Safety | Follow-up / Resume |
| --- | --- | --- | --- |
| `codex` (default) | `codex` | `codex exec --cd <cwd> --sandbox workspace-write --json` (`read-only` in design-first mode; optional `danger-full-access` when sandbox is toggled off) | `codex exec resume <thread_id>` |
| `claude` | `claude` | `claude -p --output-format stream-json --verbose --settings <session-scoped-file>` (protects main checkouts & secret paths; optional full-access toggle) | `claude --resume <session_id> -p` |
| `agy` | `agy` | Official documented flags only: `agy -p --output-format stream-json --mode <plan\|agent> --settings <session-scoped-file>`. Never uses undocumented flags or mutates `~/.gemini/antigravity-cli/settings.json`. | `agy --resume <session_id> -p` |
| `opencode` | `opencode` | `opencode run --format json --dir <cwd>` | `opencode run --session <session_id>` |
| `fast` | Fast Brain HTTP API | Built-in lightweight API adapter using `zeno_*` tools (no local shell) | Multi-turn session transcript |
| `external:<name>` | Any executable | Out-of-process JSON CLI plugin implementing `zeno-runner-v1` | Declared via `manifest` capabilities |

For built-in CLI runners (`codex`, `claude`, `agy`, `opencode`), Zeno mounts scoped domain repositories read-through by default, pre-authorizes a per-session worktree slot under `<ZENO_STATE_DIR>/worktrees/` so agents can check out an isolated branch on demand via `zeno_prepare_worktree` (or manages dedicated task-card worktrees), and runs background task-card sessions in a supervised worker (`zeno-event-router --mode runner-worker`).

## Configuration (`config/runtime.json`)

```json
{
  "task_runner": {
    "active": "codex",
    "runners": {
      "codex": { "binary": "codex", "sandbox": "workspace-write" },
      "claude": { "binary": "claude", "sandbox": true },
      "agy": { "binary": "agy", "sandbox": true },
      "opencode": { "binary": "opencode" }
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

**Default models per runner** ([design](design/task-sessions.md) §16.4): provider ids differ between runners (for example, an external plugin may list `antigravity` while the built-in `agy` runner lists `agy`), so each runner keeps its own task-session default models (global default, code tasks, non-code tasks) in `config/events.json` → `coding_loop.models_by_runner.<runner id>`, edited in *Settings → Task sessions → Default models* for the active runner and validated against that runner's model list. A runner with an entry uses only that entry; a runner without one falls back to the older shared `coding_loop.models` block. When you switch runners, the console suggests carrying the previous runner's defaults over — nothing changes until you apply and save. Cards that were already drafted keep the provider / model they stored: after a switch, a pending card drafted under another runner may name a provider the new runner lacks — change the model on the card before approving.

## Installing a Runner Plugin Package

Drop the plugin's `.zip` into *Settings → Task sessions*. Zeno checks that the package is complete and made for this computer, then shows its name, version and SHA-256. Nothing is stored or run until you confirm. Install packages only from people you trust: the checksum shows that a file is unchanged, not who made it.

- Installing never changes the default runner. A new plugin may not start Ask Zeno sub-agents until you allow it.
- Drop a newer package with the same id to upgrade. Your `args`, `env`, timeout and sub-agent switch stay, and so does the plugin's data. If the new version does not answer, the old one stays in use.
- A package replaces a hand-written entry with the same id in the same way.
- To uninstall, first choose another default runner. Uninstalling also deletes the plugin's data.

In `config/runtime.json` an installed plugin has `"command": "plugin:<id>"`. Its files are in `state/plugins/runners/<id>/`.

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
5. `<cmd> stop <session_id>` *(optional)* → cancels a running turn while preserving partial output and resume handles.
6. `<cmd> models` *(optional, when `supports_model_catalog: true`)* → returns `{ "default?", "providers": [...] }`.
7. `<cmd> open` *(optional, when `supports_open_external: true`)* ← reads `{ "session_id", "workspace_path" }` JSON on `stdin`.

### Packing a plugin

`scripts/pack-runner-plugin.mjs` turns a folder into a package (Node 20 or later and the `zip` command):

```bash
node scripts/pack-runner-plugin.mjs ./my-agent --id my-agent --label "My agent" --version 1.0.0 --command run.sh
```

It writes `my-agent-1.0.0-<os>-<arch>.zip` to the current folder (or `--out <dir>`) and prints its SHA-256. `--os` and `--arch` default to this computer; make one package per system. Dotfiles are left out.

The package holds a `plugin.json` that lists every file with its SHA-256; the [package rules](design/collector-plugins.md#6-package-and-installation) are the same as for collector plugins, with `"protocol": "zeno-runner-v1"` and without `channel` and `options`. During installation Zeno runs `<cmd> manifest` (10 s): it must answer with `"protocol": "zeno-runner-v1"`, and `id`, if given, must be `<id>` or `external:<id>`.

An installed plugin gets `ZENO_PLUGIN_STATE_DIR`, a private folder for its own data that survives upgrades. Do not write into the program folder: every version gets a new one.

See [docs/design/coding-runners.md](design/coding-runners.md) for the complete schema reference.
