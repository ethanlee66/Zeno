---
name: no-prose
description: Audit and trim Zeno rule documents (CLAUDE.md, web/AGENTS.md, skills, engineering docs) by converting prose rules into deterministic checks and deleting redundant or stale guidance. Use when rule docs grow bloated, contradict code, or need periodic hygiene.
---

# No-Prose (Rule Doc Hygiene)

Core principle: **every line of prose in an agent instruction file consumes context on every turn and still fails silently. Deterministic checks cost zero context and fail loudly.**

## Workflow

1. **Inventory target rule docs**
   - Inspect `CLAUDE.md`, `web/AGENTS.md`, `.claude/skills/*/SKILL.md`, and any referenced contributor guardrail docs (note: `templates/root/*/CLAUDE.md` is Zeno's runtime agent manual — audit separately if requested).
   - Record current line counts and extract every prescriptive sentence ("must", "never", "always", "禁止", "必须", "严禁").

2. **Classify every prose rule**

   | Category | Action |
   |---|---|
   | **Already enforced** (compiler, clippy, TS, `check-i18n.mjs`, `check-guardrails.mjs`, tests) | Delete the prose or reduce to a 1-line command/script pointer. |
   | **Mechanizable now** (grep/AST script, type constraint, clippy rule, unit or runtime test) | Convert into a deterministic check (or open a focused follow-up), then delete the prose. |
   | **Stale or contradicted by code** | Verify against real source files and delete immediately. |
   | **Duplicated across files** | Keep one canonical source of truth; replace copies with a link. |
   | **Irreducible judgment** (domain-isolation red lines, UX taste not yet lintable) | Rewrite as a crisp bullet with concrete file/symbol anchors. |

3. **Trim without losing clarity**
   - Remove historical narratives ("we used to…"), apologetic hedging, and long examples that duplicate code.
   - Prefer compact tables or bullet checklists over paragraphs.

4. **Verify after trimming**
   - Confirm every referenced file path, command, and script name still exists.
   - Run affected checks (`cargo test`, `pnpm --dir desktop run test`, `node scripts/verify-runtime.mjs`) and verify zero private leaks (`node scripts/check-leaks.mjs`, after committing).
   - Report before/after line counts, rules converted to checks, rules deleted, and rules intentionally kept.
