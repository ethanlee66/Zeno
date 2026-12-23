# AI engines and the event router

[简体中文](zh-CN/ai-engines.md)

Zeno itself never "thinks": collection, message checks, reminders and rendering are deterministic Rust. An AI engine is woken only when there is new signal, and it works through the local `zeno-mcp` server.

## Engine modes (`config/brain.json`)

Also editable in **Settings → AI engine**.

- **Local CLI (recommended)** — runs a locally logged-in `claude`, `codex`, `agy`, `opencode` or a custom CLI headlessly, mounts the local `zeno-mcp` scoped to a single domain, and needs no external scheduler or relay. Supports a local coalescing window (debounce) and a safe triage permission mode (`triage_safe`: read files + MCP tools, no shell).
- **Generic webhook (optional)** — POSTs events to your own webhook; the URL lives in the Keychain (`zeno-webhook-url`) or `ZENO_WEBHOOK_URL`.
- **Fast Brain (optional)** — an HTTP model API (OpenAI-compatible, Anthropic, Gemini or Ollama) used for Ask Zeno and, if you opt in, as a fallback for text-only one-shot jobs.
- **Paused** — no automatic triage.

## Event router

`backend/target/release/zeno-event-router --mode <mode>` wakes the AI according to `config/brain.json`. Modes: `tick`, `feishu-stream`, `feishu-bot`, `catchup`, `prescreen`, `health`, `reminders`, `housekeeping` (deterministic, no AI call), `memory-dream`, `verify-worker`.

- `--mode prescreen --dry-run` collects and decides locally without calling any AI — useful as a preview.
- `--mode tick` is new message triage as the desktop app runs it, every 30 seconds; `--mode prescreen` is the manual "run now". Timing: [background-services.md](background-services.md#new-message-triage).
- The check itself is zero-token: local rules decide whether new messages are worth an AI run (e.g. mentions of you via `triage_prescreen.self_aliases` in `config/events.json`, or `at_me` on WeChat messages); only then is the engine woken.
- The desktop app (or launchd) runs these modes on schedules; see [background-services.md](background-services.md).

## Sandboxed one-shot

Nightly memory consolidation, memory eval, isolated reply drafts and single-domain one-shot triage run as a **sandboxed one-shot**: no history, no extra tools. The engine is chosen in this order: the configured local CLI (when it supports the job) → Fast Brain (text-only jobs, and only when *one-shot fallback* `allow_oneshot_fallback` is enabled in the Fast Brain settings — off by default because it sends private memory to an HTTP API) → unsupported (memory consolidation then only runs its health check).

| Capability | Claude Code | Antigravity (agy) | Codex CLI | OpenCode / custom | Fast Brain fallback |
| --- | --- | --- | --- | --- | --- |
| Memory consolidation / memory eval / reply drafts | ✅ no tools | ✅ no tools | ✅ command tools disabled | ❌ | ✅ (opt-in) |
| Single-domain one-shot triage | ✅ (no session reuse) | ✅ (reuses the day's session) | ✅ (no session reuse) | ❌ (full triage run) | ❌ |

- **Claude Code**: text jobs run with `--tools ""`, no settings sources and no MCP, `dontAsk`, inside an empty private directory created for the run and deleted afterwards. `--allowedTools` and `--dangerously-*` are never used.
- **Codex**: `-s read-only`, `--ephemeral`; every MCP server from the user config is switched off, as are plugins / apps / hooks / web search. Text jobs also disable `shell_tool` / `unified_exec` (the run is refused if they cannot be disabled). `--ignore-user-config` is not used because it would drop custom model-provider configuration.
- The coding loop no longer calls a model to review finished work (its zero-context reviewer was removed on 2026-12-15; see [coding-loop.md](coding-loop.md)), so `coding_loop.reviewer` is ignored.
- **Recommended: Claude Code or agy.** `extra_args` from `brain.json` are kept only for agy triage / draft one-shots and dropped for every other sandboxed one-shot.
