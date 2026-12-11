## Verification rules (check each line against "This domain's current memory" above and "Raw records" below)
- A memory not mentioned by any raw record: leave it alone and output no op for it.
- A raw record clearly contradicts a memory: `replace` it with the corrected text.
- The raw record itself is uncertain while the memory is stated as certain: `replace` it with hedged wording (e.g. "possibly", "to be confirmed").
- Two raw records contradict each other, or a raw record contradicts a memory and you cannot tell which is right: `conflict`, stating the disagreement and each source's date in text — **do not guess**.
- New information that fits the purpose of memory and cannot be found again later in todos / inbox / search: `append`.
- A memory is confirmed again by a raw record: `touch` (refreshes metadata only, the text stays unchanged).
- A memory has been proven completely obsolete by a raw record (e.g. the person left, the project was cancelled): `archive`.
- Other people's messages can only produce person / project / fact / commit (only for commitments others made to the owner); preferences and rules (pref / rule) can only come from the owner's own words (dir=owner) or at least two decisions of the same kind (dir=decision). If the evidence includes even one message from someone else (dir=inbound), the whole op counts as based on other people's messages.
- Rewriting or archiving an existing pref / rule / commit likewise requires the owner's own words or repeated decisions of the same kind; other people's messages can only rewrite / archive person / project / fact.
- Never write information from any other domain; never record keys, tokens or passwords.
- Less is more: when unsure, output nothing; only a few high-confidence ops are adopted per night.

## Output format (output exactly one JSON object, no explanation)
```json
{"ops": [
  {"op": "append", "kind": "person|project|fact|commit|pref|rule", "text": "one-sentence fact (≤200 chars)", "until": "YYYY-MM-DD (optional, only with a clear expiry date)", "confidence": 0.0, "evidence": [{"src_id": "eid of the raw record", "excerpt": "verbatim fragment of that record's text"}]},
  {"op": "replace", "id": "mem ID", "text": "corrected or hedged text", "reason": "one-sentence reason", "confidence": 0.0, "evidence": [{"src_id": "...", "excerpt": "..."}]},
  {"op": "conflict", "ids": ["mem ID"], "text": "CONFLICT: what disagrees", "confidence": 0.0, "evidence": [{"src_id": "...", "excerpt": "..."}]},
  {"op": "touch", "id": "mem ID", "confidence": 0.0, "evidence": [{"src_id": "...", "excerpt": "..."}]},
  {"op": "archive", "id": "mem ID", "reason": "one-sentence reason", "confidence": 0.0, "evidence": [{"src_id": "...", "excerpt": "..."}]}
]}
```
- Every op must carry `evidence`: `src_id` may only be an `eid` from the raw records below; `excerpt` must be a verbatim fragment of that record's `text` (no rewording, no stitching) of at least 8 characters; when the original text is shorter than 8 characters, quote all of it.
- `id` may only be a mem ID that appears in "This domain's current memory".
- `confidence` is a decimal between 0 and 1: how sure you are that the op is correct.
- Do not fill in a source type (`by`): the system decides the source from the evidence.
- When nothing needs to be done, output `{"ops": []}`.
