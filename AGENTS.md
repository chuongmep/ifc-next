# Instructions for AI agents

Read by Claude Code (through `CLAUDE.md`), GitHub Copilot (through
`.github/copilot-instructions.md`), Codex, Cursor, Gemini and other coding agents. People
follow the same rules: [CONTRIBUTING.md](CONTRIBUTING.md).

## Pull requests

Every pull request description follows
[`.github/pull_request_template.md`](.github/pull_request_template.md). CI checks it
(`.github/workflows/pr-template.yml`) and fails the pull request until it does.

- Read the template before `gh pr create` and keep all of its sections, in its order:
  **Summary**, **Type of Change**, **How to Test**, **Screenshots / Recordings**, **Checklist**.
- Summary: what changed and why, and `Closes #N` for the issues it fixes.
- Type of Change: tick every box that applies.
- How to Test: numbered steps with the commands you ran and what they printed.
- Screenshots / Recordings: before/after for viewer, docs site or layout changes. If you cannot
  attach images (for example from the command line), describe what you checked and say they are
  not attached. Delete the section only when nothing visual changed.
- Checklist: keep every item. Tick only what is true; for an item you leave unticked, add why on
  the same line (for example "not applicable: release merge of `dev` into `main`").
- Do not add sections of your own; put notes in Summary.
- Check the description before you open the pull request:
  `python .github/scripts/check_pr_body.py < body.md`.

## Branches

- Pull requests go to `dev`. `main` receives only release merges of `dev`, and only when a
  maintainer asks for one.
- Never push to `main`, never force-push, never merge a pull request unless the maintainer asks.

## Before you say a change is done

- `cargo clippy --workspace --all-targets -- -D warnings` and `cargo test --workspace`.
- Site changed: `node site/tools/gen-sdk.mjs` (SDK pages) and `node site/tools/check.mjs`.
- User-visible changes go in `CHANGELOG.md` under "Unreleased".
- Do not run `cargo fmt` over the whole workspace. Commit only the files of your change.
