# Contributing to ifcnext

Thank you for helping. Bug reports with a sample IFC file, geometry fixes, bindings, exporters and
documentation are all welcome. The full guide, with the quality bar and a map of the code, is
[site/docs/contributing.html](site/docs/contributing.html).

## Build and test

You need Rust 1.87 or newer (`rust-toolchain.toml` pins the version CI uses).

```sh
cargo build --workspace
cargo test --workspace                                  # unit, integration, CLI and C ABI tests
cargo clippy --workspace --all-targets -- -D warnings
powershell -File bindings/test_all.ps1                  # every SDK whose toolchain is installed
node site/tools/gen-sdk.mjs                             # regenerate the SDK pages of the site
node site/tools/check.mjs                               # docs: links, examples, search index
```

`node site/tools/check.mjs` runs the documented examples against `target/release/ifcnext`, so build
it first with `cargo build --release -p ifcnext-cli`.

## Pull requests

- A bug fix comes with a test that fails before the fix and passes after it. A geometry fix adds a
  minimal IFC fixture under `crates/ifcnext/tests/`.
- A performance change comes with before/after numbers and proof that the output is unchanged.
- New CLI options, operations and fields are documented in `docs/` and on the site.
- Note user-visible changes in [CHANGELOG.md](CHANGELOG.md) under "Unreleased".
- Security problems are not reported in issues or pull requests: see [SECURITY.md](SECURITY.md).

## Licensing of contributions

ifcnext is licensed under [LGPL-3.0-or-later](COPYING.LESSER). By contributing, you agree that your
contribution is licensed under the same terms (inbound = outbound); there is no separate
contributor license agreement.

Every commit must be signed off to certify the
[Developer Certificate of Origin](https://developercertificate.org/), that is, that you wrote the
change or otherwise have the right to submit it under this license. Add the line with
`git commit -s`:

```
Signed-off-by: Your Name <you@example.com>
```

Do not submit code copied from other projects unless its license allows it and you say where it
comes from in the pull request.

## Code of conduct

Everyone taking part is expected to follow the [code of conduct](CODE_OF_CONDUCT.md).
