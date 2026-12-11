# Gemini triage skill (`zeno-triage`)

`zeno-triage/SKILL.md` is a triage skill for Gemini / Antigravity: through the local Zeno MCP server (server name `zeno`, tools `zeno_*`) it syncs data, extracts todos domain by domain and updates the brief.

Build artifacts are not committed; to produce a zip for upload, run from the repository root:

```bash
(cd integrations/gemini-skill && zip -r zeno-triage.zip zeno-triage)
```

Upgrading from the pre-rename skill: see `docs/MIGRATING.md`.
