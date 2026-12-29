## Summary

<!-- What does this change and why? Link related issues. -->

## Type of change

- [ ] Bug fix
- [ ] Feature
- [ ] Documentation
- [ ] Refactor / chore

## Checklist

- [ ] `cargo fmt --manifest-path backend/Cargo.toml --check`
- [ ] `cargo clippy --locked --manifest-path backend/Cargo.toml --all-targets -- -D warnings`
- [ ] `cargo test --locked --manifest-path backend/Cargo.toml`
- [ ] `(cd web && pnpm build)` and `(cd web && pnpm check:i18n)` if the console changed
- [ ] `(cd desktop && pnpm test)` if the desktop app changed
- [ ] New UI strings go through `web/src/i18n` with both zh-CN and en
- [ ] No real personal data, tokens or deployment-specific config in any commit (`node scripts/check-leaks.mjs`; only `*.example.*` templates)
- [ ] Collectors stay read-only; any new external write goes through the approval gate
- [ ] New data is recorded under the workspace it belongs to; unattended runs still handle one workspace at a time
- [ ] Docs and `CHANGELOG.md` (*Unreleased*) updated for user-visible changes

## Notes for reviewers

<!-- Security-relevant decisions, migration / compatibility notes, screenshots for UI changes. -->
