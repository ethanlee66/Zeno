# Verification-first coding loop (optional)

[简体中文 design doc](design/coding-loop.md)

The coding loop checks the work of an approved [task session](task-sessions.md) before it reaches you: real gates run on the real worktree, and you read the session's own summary next to that evidence. Zeno does not judge the acceptance items itself — the session checks them before it stops (see *Self-check* below). It is **off by default** (`coding_loop.enabled: false` in `config/events.json`; turn it on in **Settings → Task sessions**). When disabled, finished sessions produce the usual completion notice, and you can still run verification manually from the card's *QA & delivery* section in the console.

## Pipeline

1. **Optional design first** — high-risk work can require a design first (`verify.require_design_first` in `config/repos.json`, or a checkbox on the card).
2. **Isolated implementation with a self-check** — the task session works only on a local worktree branch; push / merge / messaging are forbidden. Before it stops it checks every acceptance item, runs the repository's check commands (the registered gates, else the auto-detected presets — listed in its prompt when known), fixes failures and ends its final message with a per-item ✅ / ❌ / ⚠️ list.
3. **Real snapshot and risk tier** — the actual worktree diff is collected against the commit the session branch was created at (whatever checkout the runner forked from; a mismatch with the requested base is listed as a risk note) and classified `T0` (no code change — investigation only) to `T3` (sensitive paths, large diffs, changes to build / test / CI scripts).
4. **Deterministic gates** — registered check commands (argv, no shell, scrubbed environment, timeouts) run in the real worktree. If the diff modifies a gate script, that gate is paused (a reminder, not a block: the result is *unverified*) until you trust it and re-run.
5. **Conclusion** — deterministic: `pass` (every gate ran and passed), `pass_with_notes` (e.g. a gate was inconclusive or trusted after a change), `unverified` (gates paused, missing, or none reached a result), `blocked` (a gate failed), `no_diff` (investigation only). A full-auto card always still waits for your confirmation, and an *unverified* one says so.
6. **Bounded rework** — in `advisory` mode (default) a failed gate gives you a one-click *send back for rework* button. Automatic rework only happens for repositories with `verify.mode: "active"` in `config/repos.json`, and stops on any of four circuit breakers: round limit (`max_fix_rounds`), same failure twice, scope blow-up, time budget (`budget_minutes`).
7. **Evidence-based delivery pack** — a one-page report (gate evidence plus the **session summary**: the session's last message, or `DELIVERY.md` for non-code cards), a PR / MR draft and a domain-isolated reply draft. **Nothing is pushed, created or sent automatically**; after you merge, merge tracking reminds you to close the todo.

Sessions that end **failed or cancelled** get no automatic QA — just the usual completion notice; you can still run it by hand from the card (e.g. after resuming the session in the runner). A rework round whose session fails ends the record with an error instead of waiting. The session summary is shown as a quote under 「会话总结（会话自述，未经 Zeno 核实）」 — it is the session's own account; long texts keep the beginning and the end (where the self-check list is).

The zero-context AI reviewer that used to check the acceptance items was removed on 2026-12-15; `coding_loop.reviewer` and `max_llm_calls` are ignored (and dropped on the next save from the console).

## Configuration

Most settings are edited in the console under **Settings → Coding loop**: on/off, domain scope (all or selected, with exclusions), pilot repositories, and under *Advanced* the rework round limit, the time budget, the harvest notice and automatic reply drafts. Saving validates every value (out-of-range numbers are rejected, not clamped), refuses to overwrite a `config/events.json` that is not valid JSON, and keeps `_comment` and any keys the console does not show.

The file itself is `config/events.json` → `coding_loop` (see `config/events.example.json`): `enabled`, `mode`, `domains`, `exclude_domains`, `repos`, `max_concurrent`, `max_fix_rounds`, `budget_minutes`, gate timeouts, `allow_auto_detect_gates`, `notify_on_harvest`, `auto_draft_reply`, `general`.

`general` configures the **non-code review of task sessions** (cards that run in their own session folder instead of a git repository; [design](design/task-sessions.md) §3): `{"enabled": false, "domains": ["*"], "exclude_domains": [], "auto_rework": false, "max_input_mb": 100, "max_delivery_mb": 200}`. With `enabled`, a finished session's deliverables are checked automatically (the harvest notice waits for the result unless `notify_on_harvest`); its domain scope is independent of the code loop's, and `repos` never applies. The checks are deterministic: a missing `DELIVERY.md` or a delivery that claims something was sent / submitted / posted / booked blocks; otherwise the delivery is ready and you read `DELIVERY.md` (whose closing *Self-check* section the session writes item by item) as the summary. A blocked delivery offers *send back* (a rework ticket listing those findings and asking to fix the folder and update `DELIVERY.md`); it is sent automatically only with `auto_rework`, behind the same round / same-error / budget breakers. Re-harvest after rework re-archives the deliverables as the next manifest version. Manual review from the card is always available. `max_input_mb` / `max_delivery_mb` (1–1024) cap the input materials copied in and the deliverables archived.

When a card ends badly — the checks still fail after rework stopped, you reject the card with a reason, or you dismiss / send back a verdict with a note — Zeno makes one Fast Brain call to draft at most two reusable lessons as **pending** memory proposals in the card's domain (evidence `task:<domain>:<card id>`); nothing is written to memory until you approve it.

`repos` limits automatic work to pilot repositories: when the key is absent every repository is eligible; a list (absolute paths, compared after resolving symlinks) restricts automatic verification and auto-rework to those repositories, and an empty list turns both off. It is re-checked when a queued run starts and before each automatic rework round. Running verification by hand from a card is always allowed.

Per repository, `config/repos.json` → `verify` (see `config/repos.example.json`; edited in the file only, never through the console): `mode` (`advisory` / `active`), `min_tier`, `require_design_first`, `sensitive_paths`, `gates`, `e2e_hint`. Host-side configuration always wins over files inside the repository.

The full design (in Chinese) is in [design/coding-loop.md](design/coding-loop.md).
