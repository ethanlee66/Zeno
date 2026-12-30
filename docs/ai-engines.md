# AI engines and the event router

[简体中文](zh-CN/ai-engines.md)

Zeno itself never "thinks": collection, message checks, reminders and rendering are deterministic Rust. An AI engine is woken only when there is new signal, and it works through the local `zeno-mcp` server.

## Engine modes (`config/brain.json`)

Also editable in **Settings → AI engine**.

- **Local CLI (recommended)** — runs a locally logged-in `claude`, `codex`, `agy`, `opencode` or a custom CLI headlessly, mounts the local `zeno-mcp` scoped to a single domain, and needs no external scheduler or relay. Supports a local coalescing window (debounce). Background triage with `claude`, `codex` and `agy` only reads files and uses the MCP tools; OpenCode and custom CLIs follow their own permission settings.
- **Generic webhook (optional)** — POSTs events to your own webhook; the URL lives in the Keychain (`zeno-webhook-url`) or `ZENO_WEBHOOK_URL`.
- **Fast Brain (optional)** — an HTTP model API (OpenAI-compatible, Anthropic, Gemini or Ollama) used for Ask Zeno and, if you opt in, as a fallback for text-only one-shot jobs.
- **Paused** — no automatic triage.

## Download and sign in from Zeno

The welcome panel and **Settings → AI engine** can set up `claude`, `codex` and `agy` for you (`backend/src/setup/brain_api/connect.rs`). Nothing starts without a click.

- **Download**: runs the install command each vendor documents (`https://claude.ai/install`, `https://chatgpt.com/codex/install`, `https://antigravity.google/cli/install`, each `.sh` or, on Windows, `.ps1`). It installs for your user only, and the vendor's installer may add its folder to the `PATH` of your shell. The desktop apps of Codex, Antigravity and Claude do not replace the CLI.
- **Sign in**: runs the CLI's own sign-in, which opens the browser on the computer Zeno runs on. The CLI keeps the credentials; Zeno never sees them.
- Both use the [proxy](configuration.md) set in Zeno, or else the one of the system. A download can take long on a slow connection and can be cancelled.

## Event router

`backend/target/release/zeno-event-router --mode <mode>` wakes the AI according to `config/brain.json`. Modes: `tick`, `feishu-stream`, `feishu-bot`, `catchup`, `prescreen`, `health`, `reminders`, `housekeeping` (deterministic, no AI call), `memory-dream`, `verify-worker`.

- `--mode prescreen --dry-run` collects and decides locally without calling any AI — useful as a preview.
- `--mode tick` is new message triage as the desktop app runs it, every 30 seconds; `--mode prescreen` is the manual "run now". Timing: [background-services.md](background-services.md#new-message-triage).
- The check itself is zero-token: local rules decide whether new messages are worth an AI run (e.g. mentions of you via `triage_prescreen.self_aliases` in `config/events.json`, or `at_me` on WeChat messages); only then is the engine woken.
- The desktop app (or launchd) runs these modes on schedules; see [background-services.md](background-services.md).

## Sandboxed one-shot

Nightly memory consolidation, memory eval, reply drafts and single-domain one-shot triage run as a **sandboxed one-shot**: no extra tools, and no history except for triage (below). The engine is chosen in this order: the configured local CLI (when it supports the job) → Fast Brain (text-only jobs, and only when *one-shot fallback* `allow_oneshot_fallback` is enabled in the Fast Brain settings — off by default because it sends private memory to an HTTP API) → unsupported (memory consolidation then only runs its health check).

| Capability | Claude Code | Antigravity (agy) | Codex CLI | OpenCode / custom | Fast Brain fallback |
| --- | --- | --- | --- | --- | --- |
| Memory consolidation / memory eval / reply drafts | ✅ no tools | ✅ no tools | ✅ command tools disabled | ❌ | ✅ (opt-in) |
| Single-domain one-shot triage | ✅ (continues the day's session) | ✅ (continues the day's session) | ✅ (continues the day's session) | ❌ (full triage run, new each time) | ✅ after the main engine failed, new each time |

- **Triage sessions**: triage of a workspace continues one conversation through the day, for at most 12 runs, so the rules and earlier messages are read from the provider's cache. Each run adds only the memory lines the conversation has not seen; it starts afresh when a rule or preference changes, a line it has seen is edited or removed, or the engine, model or effort changes. The CLI keeps these conversations in its own history folder, like any other. `"triage_reuse_session": false` in `config/brain.json` makes every run a new conversation that is not kept.
- **Triage on Fast Brain**: with *Fall back to Fast Brain when the main engine fails* on, a failed triage run is repeated there with the same rules, and adds, updates and closes to-dos. If that fails too, the messages stay open for the next run. Your memory goes along only when *one-shot fallback* is on as well.
- **Claude Code**: text jobs run with `--tools ""`, no settings sources and no MCP, `dontAsk`, inside an empty private directory created for the run and deleted afterwards. `--allowedTools` and `--dangerously-*` are never used.
- **Codex**: `-s read-only`, `--ephemeral`; every MCP server from the user config is switched off, as are plugins / apps / hooks / web search. Text jobs also disable `shell_tool` / `unified_exec` (the run is refused if they cannot be disabled). `--ignore-user-config` is not used because it would drop custom model-provider configuration.
- No separate model reviews finished work (the zero-context reviewer was removed on 2026-12-15; see [coding-loop.md](coding-loop.md)), so `coding_loop.reviewer` is ignored.
- **Recommended: Claude Code or agy.** `extra_args` from `brain.json` are kept only for agy triage / draft one-shots and dropped for every other sandboxed one-shot.
