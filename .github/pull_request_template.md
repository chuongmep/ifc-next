<!-- Pull requests go to the `dev` branch, not `main` (see CONTRIBUTING.md). -->

## What and why

<!-- What does this change, and why? Link the issue it fixes, if any. -->

## Evidence

<!-- A test that fails before and passes after, benchmark numbers, or the command you ran and its output. -->

## Checklist

- [ ] `cargo test --workspace` and `cargo clippy --workspace --all-targets -- -D warnings` pass
- [ ] Docs updated (`docs/`, `site/`), and `node site/tools/gen-sdk.mjs` + `node site/tools/check.mjs` pass if the site changed
- [ ] User-visible changes noted in `CHANGELOG.md` under "Unreleased"
- [ ] Every commit is signed off (`git commit -s`, see CONTRIBUTING.md); my contribution is under LGPL-3.0-or-later
