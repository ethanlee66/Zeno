# Verification-first coding loop (optional)

[简体中文 design doc](design/coding-loop.md)

The coding loop checks the work of an approved [T3 Code session](t3-cards.md) before it reaches you, so you decide on first-hand evidence instead of the agent's self-report. It is **off by default** (`coding_loop.enabled: false` in `config/events.json`). When disabled, finished sessions produce the usual completion notice, and you can still run verification manually from the card's *Verification & delivery* section in the console.

## Pipeline

1. **Optional pre-dispatch triage** — a time-boxed read-only look at the target repository (`predispatch_timeout_secs`) finds candidate files and flags requests that need clarification first. High-risk work can require a design first (`verify.require_design_first` in `config/projects.yaml`, or a checkbox on the card).
2. **Isolated implementation** — the T3 session works only on a local worktree branch; push / merge / messaging are forbidden.
3. **Real snapshot and risk tier** — the actual worktree diff is collected and classified `T0` (no code change — investigation only) to `T3` (sensitive paths, large diffs, changes to build / test / CI scripts).
4. **Deterministic gates** — registered check commands (argv, no shell, scrubbed environment, timeouts) run in the real worktree. If the diff modifies a gate script, execution pauses until you trust it.
5. **Zero-context independent review** — a read-only reviewer with no implementation history checks the requirement against evidence (`coding_loop.reviewer.engine: "readonly"`; engine capabilities in [ai-engines.md](ai-engines.md)). Verdict: `pass` / `pass_with_notes` / `block`.
6. **Bounded rework** — in `advisory` mode (default) you get a report plus a one-click *send back to T3* button. Automatic rework only happens for repositories with `verify.mode: "active"` in `config/projects.yaml`, and stops on any of four circuit breakers: round limit (`max_fix_rounds`), same failure twice, scope blow-up, time / call budget (`budget_minutes`, `max_llm_calls`).
7. **Evidence-based delivery pack** — a one-page report (verified vs. not verified), a PR / MR draft and a domain-isolated reply draft. **Nothing is pushed, created or sent automatically**; after you merge, merge tracking reminds you to close the todo.

## Configuration

`config/events.json` → `coding_loop` (see `config/events.example.json`): `enabled`, `mode`, `domains`, `exclude_domains`, `max_concurrent`, `max_fix_rounds`, `budget_minutes`, `max_llm_calls`, gate timeouts, `reviewer`, `notify_on_harvest`, `auto_draft_reply`, `predispatch_timeout_secs`.

Per repository, `config/projects.yaml` → `verify` (see `config/projects.example.yaml`): `mode` (`advisory` / `active`), `min_tier`, `require_design_first`, `sensitive_paths`, `gates`, `e2e_hint`. Host-side configuration always wins over files inside the repository.

The full design (in Chinese) is in [design/coding-loop.md](design/coding-loop.md).
