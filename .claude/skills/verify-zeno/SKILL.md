---
name: verify-zeno
description: Verify Zeno changes against docs/feature-map.md and an isolated `zeno-server --demo` instance via `scripts/verify-runtime.mjs`, delivering real command and runtime evidence instead of assumptions. Use after modifying Zeno backend, web console, or desktop code, and before reporting a task complete.
---

# Verify Zeno

Core rule: **do not claim a change works until real checks and an isolated runtime probe pass.**

## Workflow

1. **Map impact first (`docs/feature-map.md`)**
   - Identify which console paths and invariants your change touches (Onboarding, Today & Todo Workbench, Ask Zeno, Sources & Workspaces, Task Session Approval & Detail, Status & Health Banner).
   - Confirm critical invariants: human-in-the-loop external writes, everything attributed to its workspace, and single-space UI invisibility when only one workspace exists.

2. **Run layered static & unit checks**
   - Cross-repo guardrails (prompts, backend, structured toast, desktop):
     ```bash
     node scripts/check-guardrails.mjs
     ```
   - Backend changes:
     ```bash
     cargo test --no-fail-fast --manifest-path backend/Cargo.toml
     cargo clippy --locked --manifest-path backend/Cargo.toml --all-targets -- -D warnings
     ```
   - Web console changes:
     ```bash
     pnpm --dir web check:ui
     node web/scripts/check-i18n.mjs --max 0
     pnpm --dir web test
     pnpm --dir web build
     ```
   - Desktop changes:
     ```bash
     pnpm --dir desktop run test
     ```

3. **Run isolated runtime verification**
   - Ensure a `zeno-server` binary (`backend/target/{release,debug}/zeno-server`) and `web/dist` exist.
   - Run the isolated probe (random localhost port + throwaway temp dir + `--demo`, never touching real user data):
     ```bash
     node scripts/verify-runtime.mjs
     ```
   - For UI, routing, modal, or console behavior changes, add headless browser verification when Playwright is available:
     ```bash
     node scripts/verify-runtime.mjs --browser=auto
     ```
     Use `--browser` to require zero `console.error` / `pageerror` / 5xx checks, and add `--keep-screenshots` only when you need to inspect the rendered PNGs (delete the printed temp screenshot directory after inspection).

4. **Check privacy hygiene** (every commit becomes public when pushed)
   - `node scripts/check-guardrails.mjs`, and after committing `node scripts/check-leaks.mjs`.
   - Look at new images, archives and commit messages yourself: names and screenshots of real data are not found reliably.

## Deliverable Format

Report concisely with verified vs unverified facts separated:
- **Verified**: exact commands run, pass/fail status, and feature-map anchors exercised.
- **Unverified / Skipped**: anything not run locally (e.g., Playwright unavailable, release-only path) and why.
- **Residual risks**: any edge case or follow-up check still needed.
