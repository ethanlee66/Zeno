

## Auto-draft task session cards (only this domain `{id}`)
- This domain's code repositories:
{lines}
- **Draft** for work that needs a real output and can be done on a computer: research, analysis, writing documents, reviewing material, tidying data, writing code or investigating problems (errors, exceptions, hangs, unusually slow runs, billing anomalies, broken features). Right after `zeno_add_todo`, call `zeno_propose_task_session(domain="{id}", todo_id=<the id just returned>, repo=<for code work: repository name or absolute local path; leave empty for non-code tasks to use a separate session folder>, summary=<concise summary of what to do and the expected output>, acceptance=[<3-7 checkable statements, e.g. "compares at least two options", "every conclusion cites its source">], reason=<one sentence>, source_ids=[<message IDs specific to this item>]{token_arg})`.
- **Do not draft** for bookings, appointments, travel, offline errands or personal chores; anything that needs the owner to attend, decide or sign; messages that a sentence or two can answer; small talk; items already claimed or closed by others. Do not draft a non-code item when you cannot say what "done" means (empty acceptance).
- This only drafts a card awaiting the owner's approval and never starts a session; call it once per item — less is more.
- When the tool returns `created=false` (duplicate / daily limit reached / missing acceptance checklist / invalid repository path), just continue; do not retry or rewrite the arguments.