# Verification-first coding loop (optional)

[简体中文 design doc](design/coding-loop.md)

The coding loop checks the work of an approved [task session](task-sessions.md) before it reaches you, so you decide on first-hand evidence instead of the agent's self-report. It is **off by default** (`coding_loop.enabled: false` in `config/events.json`; turn it on in **Settings → Task sessions**). When disabled, finished sessions produce the usual completion notice, and you can still run verification manually from the card's *QA & delivery* section in the console.

## Pipeline

1. **Optional pre-dispatch triage** — a time-boxed read-only look at the target repository (`predispatch_timeout_secs`) finds candidate files and flags requests that need clarification first. High-risk work can require a design first (`verify.require_design_first` in `config/projects.yaml`, or a checkbox on the card).
2. **Isolated implementation** — the task session works only on a local worktree branch; push / merge / messaging are forbidden.
3. **Real snapshot and risk tier** — the actual worktree diff is collected and classified `T0` (no code change — investigation only) to `T3` (sensitive paths, large diffs, changes to build / test / CI scripts).
4. **Deterministic gates** — registered check commands (argv, no shell, scrubbed environment, timeouts) run in the real worktree. If the diff modifies a gate script, execution pauses until you trust it.
5. **Zero-context independent review** — a read-only reviewer with no implementation history checks the requirement against evidence (`coding_loop.reviewer.engine: "readonly"`; engine capabilities in [ai-engines.md](ai-engines.md)). Verdict: `pass` / `pass_with_notes` / `block`.
6. **Bounded rework** — in `advisory` mode (default) you get a report plus a one-click *send back for rework* button. Automatic rework only happens for repositories with `verify.mode: "active"` in `config/projects.yaml`, and stops on any of four circuit breakers: round limit (`max_fix_rounds`), same failure twice, scope blow-up, time / call budget (`budget_minutes`, `max_llm_calls`).
7. **Evidence-based delivery pack** — a one-page report (verified vs. not verified), a PR / MR draft and a domain-isolated reply draft. **Nothing is pushed, created or sent automatically**; after you merge, merge tracking reminds you to close the todo.

## Configuration

Most settings are edited in the console under **Settings → Coding loop**: on/off, domain scope (all or selected, with exclusions), pilot repositories, review effort, and under *Advanced* the rework round limit, time and model-call budgets, the harvest notice and automatic reply drafts. Saving validates every value (out-of-range numbers are rejected, not clamped), refuses to overwrite a `config/events.json` that is not valid JSON, and keeps `_comment` and any keys the console does not show.

The file itself is `config/events.json` → `coding_loop` (see `config/events.example.json`): `enabled`, `mode`, `domains`, `exclude_domains`, `repos`, `max_concurrent`, `max_fix_rounds`, `budget_minutes`, `max_llm_calls`, gate timeouts, `reviewer`, `notify_on_harvest`, `auto_draft_reply`, `predispatch_timeout_secs`, `general`.

`general` configures the **non-code review of task sessions** (cards that run in their own session folder instead of a git repository; [design](design/task-sessions.md) §3): `{"enabled": false, "domains": ["*"], "exclude_domains": [], "auto_rework": false, "max_input_mb": 100, "max_delivery_mb": 200}`. With `enabled`, a finished session's deliverables are reviewed automatically (the harvest notice waits for the verdict unless `notify_on_harvest`); its domain scope is independent of the code loop's, and `repos` never applies. A zero-context read-only reviewer runs in the session folder and checks `DELIVERY.md`, the archived manifest and extracted deliverable text against the card's acceptance checklist (or four generic checks when it is empty); a missing `DELIVERY.md` or a delivery that claims something was sent / submitted / posted / booked fails deterministically. A failed review offers *send back* (a generic rework ticket asking to fix the folder and update `DELIVERY.md`); it is sent automatically only with `auto_rework`, behind the same round / same-error / budget breakers. Re-harvest after rework re-archives the deliverables as the next manifest version. Manual review from the card is always available. `max_input_mb` / `max_delivery_mb` (1–1024) cap the input materials copied in and the deliverables archived.

When a card ends badly — the review still fails after rework stopped, you reject the card with a reason, or you dismiss / send back a verdict with a note — Zeno makes one Fast Brain call to draft at most two reusable lessons as **pending** memory proposals in the card's domain (evidence `task:<domain>:<card id>`); nothing is written to memory until you approve it.

`repos` limits automatic work to pilot repositories: when the key is absent every repository is eligible; a list (absolute paths, compared after resolving symlinks) restricts automatic verification and auto-rework to those repositories, and an empty list turns both off. It is re-checked when a queued run starts and before each automatic rework round. Running verification by hand from a card is always allowed.

Per repository, `config/projects.yaml` → `verify` (see `config/projects.example.yaml`): `mode` (`advisory` / `active`), `min_tier`, `require_design_first`, `sensitive_paths`, `gates`, `e2e_hint`. Host-side configuration always wins over files inside the repository.

The full design (in Chinese) is in [design/coding-loop.md](design/coding-loop.md).
