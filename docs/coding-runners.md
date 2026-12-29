# Pluggable Coding & Task Runners

[简体中文](zh-CN/coding-runners.md) · [Architecture design](design/coding-runners.md)

Zeno decouples session orchestration (dispatching, queueing, git worktrees, plan approval, deliverables) from the underlying coding agent CLI. You can switch between built-in CLI runners or plug in any custom coding agent via the `zeno-runner-v1` external plugin protocol.

## Built-in Runners

Configure the active runner in *Settings → Runners → Task runner* or in `config/runtime.json` (`task_runner.active`):

| Runner ID | CLI / Engine | Execution Mode & Safety | Follow-up / Resume |
| --- | --- | --- | --- |
| `codex` (default) | `codex` | `codex exec --json -C <cwd> --dangerously-bypass-approvals-and-sandbox`: full access; `-s read-only` for chats in review mode | `codex exec resume <thread_id>` |
| `claude` | `claude` | `claude -p --output-format stream-json --verbose --settings <session-scoped JSON> --dangerously-skip-permissions`: full access, no protected paths | `claude --resume <session_id> -p` |
| `agy` | `agy` | Official documented flags only: `agy --output-format stream-json --dangerously-skip-permissions --settings <session-scoped-file>`: full access, no protected paths. Never uses undocumented flags or mutates `~/.gemini/antigravity-cli/settings.json`. | `agy --resume <session_id> -p` |
| `opencode` | `opencode` | `opencode run --format json --dir <cwd>` | `opencode run --session <session_id>` |
| `fast` | Fast Brain HTTP API | Built-in lightweight API adapter using `zeno_*` tools (no local shell) | Multi-turn session transcript |
| `external:<name>` | Any executable | Out-of-process JSON CLI plugin implementing `zeno-runner-v1` | Declared via `manifest` capabilities |

For built-in CLI runners (`codex`, `claude`, `agy`, `opencode`), Zeno opens the workspace's repositories to the session, sets up a per-session worktree slot under `<ZENO_STATE_DIR>/worktrees/` so agents can check out an isolated branch on demand via `zeno_prepare_worktree` (child threads for a repository get their worktree at the start), and runs sessions in a supervised worker (`zeno-event-router --mode runner-worker`).

### Resident processes

Inside the running console server, `codex` (`codex app-server`), `claude` (one stream-json process per session, ended after 15 idle minutes) and `agy` (`agy acp`) keep their process between turns and run the turn on a thread of `zeno-server`. The commands in the table are used when such a process cannot start, or when a repository needs git settings of its own. A turn running this way ends when Zeno restarts. A stopped turn that does not end within a few seconds takes its process down, so it cannot go on editing files.

`agy acp` finds MCP servers by name across the whole process, so Zeno registers one server per conversation as `zeno_s<hash>`. The workspace's own `zeno` entry (`.agents/mcp_config.json`) belongs to no conversation there: Zeno starts it with `ZENO_MCP_UNBOUND=1`, and it refuses every call. Set nothing by hand.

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

**Allow Ask Zeno to hand out work** ([how it works](ask-zeno.md#handing-out-work)): Ask Zeno sends work only to a runner that allows it. New child threads use the active runner; an existing session keeps its own. A plugin as the active runner only does the work, Ask Zeno [keeps answering itself](ask-zeno.md#models). The switch is on by default for `codex`, `claude` and `agy`, and off for `opencode` and every external plugin, whose sandbox Zeno cannot see. A dispatched session is not approved one by one, so think twice before you combine this switch with full access. Change it in the runner settings, or set `task_runner.runners.<id>.allow_spawn` / `task_runner.external.<name>.allow_spawn`.

**Default models per runner** ([design](design/task-sessions.md) §16.4): provider ids differ between runners (for example, an external plugin may list `antigravity` while the built-in `agy` runner lists `agy`), so each runner keeps its own default models (global default, code tasks, non-code tasks) in `config/events.json` → `coding_loop.models_by_runner.<runner id>`, edited in *Settings → Runners → default models* for the active runner and validated against that runner's model list. A runner with an entry uses only that entry; a runner without one falls back to the older shared `coding_loop.models` block. When you switch runners, the console suggests carrying the previous runner's defaults over — nothing changes until you apply and save. Sessions that already exist keep their runner and model.

## Installing a Runner Plugin Package

Drop the plugin's `.zip` into *Settings → Runners*. Zeno checks that the package is complete and made for this computer, then shows its name, version and SHA-256. Nothing is stored or run until you confirm. Install packages only from people you trust: the checksum shows that a file is unchanged, not who made it.

- Installing never changes the default runner. A new plugin does not get work from Ask Zeno until you allow it.
- Drop a newer package with the same id to upgrade. Your `args`, `env`, timeout and **Allow Ask Zeno to hand out work** switch stay, and so does the plugin's data. If the new version does not answer, the old one stays in use.
- A package replaces a hand-written entry with the same id in the same way.
- To uninstall, first choose another default runner. Uninstalling also deletes the plugin's data.

In `config/runtime.json` an installed plugin has `"command": "plugin:<id>"`. Its files are in `state/plugins/runners/<id>/`.

## T3 Code

`zeno-runner-t3` runs task sessions as threads of [T3 Code](https://github.com/pingdotgg/t3code), for macOS and Linux. It is part of this repository but not of the app, so you build it yourself (Rust, see [CONTRIBUTING](../CONTRIBUTING.md)). T3 Code must be running, and its `t3` command installed.

```bash
cargo build --release --manifest-path backend/Cargo.toml --bin zeno-runner-t3
mkdir -p /tmp/t3-runner && cp backend/target/release/zeno-runner-t3 /tmp/t3-runner/
node scripts/pack-runner-plugin.mjs /tmp/t3-runner --id t3 --label "T3 Code" --version 1.0.0 --command zeno-runner-t3
```

Drop the resulting `t3-1.0.0-<os>-<arch>.zip` into *Settings → Runners* and choose **T3 Code**. The id must be `t3`. Without a package, name the program by hand:

```json
{ "task_runner": { "external": { "t3": { "label": "T3 Code", "command": "/abs/path/to/zeno-runner-t3" } } } }
```

Optional settings in `config/runtime.json` → `task_runner.runners.t3`: `bin` (path of `t3`, if Zeno does not find it), `base_dir` (T3 Code's data folder, if not `$T3CODE_HOME` or `~/.t3`) and `models` (models to add to the list, `{"<provider instance>": ["<model>"]}`).

T3 Code threads use T3 Code's own permission settings, which Zeno cannot see. They cannot run read-only, so Ask Zeno refuses T3 Code while its chat permission is **Ask each time** (the default). While a thread waits for an answer or an approval, the to-do or chat shows **Waiting for you** with a link; respond in T3 Code.

**Stop** in Zeno interrupts the thread's current run. For that Zeno asks T3 Code for a one-minute credential, uses it on this computer only and revokes it right away; nothing is stored. When the run cannot be stopped, Zeno says that the task may still be running: stop it in T3 Code.

Zeno's own tools (`zeno_*`) and its `git push` lock do not reach an external runner. The agent is told so, together with the rule that merging, pushing and releasing need you to name them, but nothing enforces that rule.

The model list comes from files T3 Code keeps for itself, so it can become incomplete after a T3 Code update; stopping also relies on interfaces that are not public ([details](design/t3-runner.md)).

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
     "supports_model_catalog": false,
     "supports_open_external": false,
     "supports_read_only": false
   }
   ```
   `supports_read_only` (default `false`): a session started with `"design_only": true` changes nothing, and neither do its follow-ups. **Ask Zeno refuses a plugin that does not declare it while the chat permission is "Ask each time"**, the default, for new and for continued conversations.
2. `<cmd> start` ← reads `StartSessionRequest` JSON on `stdin`, returns `StartSessionResult` JSON (`{ "session_id", "worktree_path?", "branch?", "link?", "provider?", "model?" }`).
3. `<cmd> status <session_id> [--messages <N>]` → returns `SessionSnapshot` JSON (`{ "state": "running|idle|completed|failed|cancelled", "updated_at?", "messages": [{ "role", "text" }], "link?", "provider?", "model?", "branch?", "worktree_path?", "error?", "waiting_for_owner?" }`). Zeno removes secrets from `messages` and `error`. Set `"waiting_for_owner": true` while a `running` turn needs an answer or an approval in your own app; Zeno then shows "Waiting for you", with `link` (http or https; the phone opens https only) to open it. In Ask Zeno, `idle` ends a turn once its new reply is there; before that, Zeno keeps waiting.
4. `<cmd> send <session_id>` *(optional, when `supports_followup: true`)* ← reads `{ "message", "mode?" }` JSON on `stdin`.
5. `<cmd> stop <session_id>` *(optional)* → cancels a running turn while preserving partial output and resume handles, and prints JSON such as `{ "ok": true }` within 15 s. Exit `0` only when the turn has really ended, also when nothing was running. After any other exit code, or without this command, Zeno tells the owner that the task may still be running and must be stopped in your app; what you print to `stderr` goes to Zeno's log.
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
