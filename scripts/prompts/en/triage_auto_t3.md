

## Auto-draft dev cards (only this domain `{id}`)
- This domain's code repositories:
{lines}
- For a **clear** bug / requested change, or a **problem that needs investigating** reported by a customer / tester (errors, exceptions, hangs, very slow or unusually long generation, billing or charging anomalies, broken features), call `zeno_propose_t3_session(domain="{id}", todo_id=<the id just returned>, repo=<repository name or absolute local path, optional; leave empty to auto-match>, summary=<concise summary of symptom and expectation>, reason=<one sentence>, source_ids=[<message IDs specific to this item>]{token_arg})` right after `zeno_add_todo`.
- This only drafts a card awaiting the owner's approval and never starts a session; the card investigates first and then decides whether to change code. Do not call it for small talk, usage questions that need no code reading, or issues already claimed or closed by others; call it once per item — less is more.
- When the tool returns `created=false` (duplicate / daily limit reached / invalid repository path), just continue; do not retry or rewrite the arguments.