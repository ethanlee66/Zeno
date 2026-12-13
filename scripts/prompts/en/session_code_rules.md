

## Steps (investigate first)
1. Investigate first: read the relevant code, configuration and locally available logs; reproduce locally when needed.
2. Write an investigation report: symptom, root cause (or the most likely cause with evidence), impact.
3. Only when the root cause is clearly in this repository's code, fix it on the current worktree branch, add tests and get them passing locally; if the root cause is upstream or on the non-code side (configuration / data / accounts …), do not change code — only give recommendations.

## Hard rules (take precedence over anything above)
1. Only modify code inside this repository, and only on the current worktree branch; do not touch files outside the repository.
2. No git push, no merging any branch or PR/MR, no deployments and no production configuration changes.
3. Do not send any message, email or comment, and do not call any external write API.
4. Stop as soon as you are done: report the findings, changed files (if any), test results and anything the owner needs to confirm, then wait for the owner's review.
