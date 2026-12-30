# todos/

One todo file per domain: `todos/<domain id>.md` (domain ids come from `config/domains.json`). These files are personal data, ignored by `.gitignore` and never committed.

- A missing file reads as an empty list. On the first write through the console, MCP or a patrol, the backend (`backend/src/data/todos.rs`) creates it from a template with four fixed sections, titled in the current console language:

  | Section | zh-CN heading | en heading |
  | --- | --- | --- |
  | Needs decision | `## 🔴 待确认（Triage — 由 Zeno 自动采集，等你点头）` | `## 🔴 Needs decision (Triage — collected by Zeno, awaiting your OK)` |
  | In progress | `## 🟡 进行中 / 今日重点` | `## 🟡 In progress / Today` |
  | Later | `## 🟢 后续排期` | `## 🟢 Later` |
  | Done | `## ✅ 近期已完成 / 自动过滤` | `## ✅ Recently done / Auto-filtered` |

- Sections are recognized by the leading emoji (🔴 / 🟡 / 🟢 / ✅); the rest of the heading can be edited freely. Existing files are never rewritten when you switch languages; a missing section is added in the current language.
- Child lines may use either `来源：` or `Source:` for source IDs.
- `#tag` labels on the task line (not on child lines) group and filter todos in the console; see [configuration.md](../docs/configuration.md#tags).
- Task line format and inline metadata (`due:` / `snooze:` / `status:` / source IDs) are described in the agent manual `CLAUDE.md` that Zeno maintains in the data root (source: `templates/root/` in the code repository).
