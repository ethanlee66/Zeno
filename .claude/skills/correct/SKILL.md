---
name: correct
description: Turn recent user corrections, review feedback, or recurring agent mistakes in Zeno into permanent guardrails using the strict hierarchy Architecture > Types/Lint/CI > Tests > Docs. Use when the user corrects behavior, flags a recurring bug, or asks to prevent a mistake from happening again.
---

# Correct (Guardrail Distillation)

Goal: **prevent the same mistake from happening twice by sinking the fix to the strongest deterministic layer possible.**

## Enforcement Ladder (Highest Leverage First)

Always evaluate from Level 1 down to Level 4. Stop at the highest level that cleanly prevents the failure; do not add prose if a lower-level check can enforce it automatically.

1. **Architecture (make invalid states unrepresentable)**
   - Centralize boundary checks in one choke point (e.g., `backend/src/engines/brain/scope_paths.rs` for the paths an unattended run may read, `web/src/components/ui/` for Radix UI primitives, `scripts/verify-runtime.mjs` for temp-dir isolation).
   - Remove footgun APIs or duplicate code paths instead of warning people not to call them.

2. **Types / Lint / CI (fail fast before merge)**
   - Encode invariants in Rust types/enums, `cargo clippy -- -D warnings`, TypeScript strict types, or static checks (`web/scripts/check-i18n.mjs`, `scripts/check-guardrails.mjs`, `.github/workflows/ci.yml`).
   - Prefer narrow, zero-false-positive static checks over vague lint ignores.

3. **Tests (lock in regression behavior)**
   - Add a minimal, fast regression test that fails without the fix and passes with it:
     - Rust unit/integration test using `tempfile` (never touching real data roots).
     - Desktop test under `desktop/src/tests/`.
     - Isolated runtime assertion in `scripts/verify-runtime.mjs`.

4. **Docs (last resort — only for irreducible human judgment)**
   - Only when Levels 1–3 cannot express the rule, add **one concise bullet** to the single authoritative file (`CLAUDE.md`, `web/AGENTS.md`, or `docs/feature-map.md`) with concrete file/symbol pointers.
   - Never duplicate the same rule across multiple markdown files.

## Workflow

1. **Capture the failure**: state the exact wrong behavior, root cause in code/process, and where it surfaced.
2. **Pick the layer**: choose the highest applicable level (1 → 4) and state briefly why higher levels do not fit if choosing Level 3 or 4.
3. **Implement & deduplicate**: land the guardrail, and remove any now-redundant prose warning it replaces.
4. **Prove it works**: run the relevant check/test to confirm it catches the violation and passes on the fixed tree.
